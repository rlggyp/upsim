use async_snmp::agent::Agent;
use async_snmp::oid;
use std::env::VarError;
use std::sync::Arc;
use upsim::{Phases, UpsHandler, seed};

// Usage: upsim [--bind <addr:port>] [--alarm] [--input-phases {1,3}] [--output-phases {1,3}]
// Env fallbacks: UPSIM_BIND, UPSIM_ALARM, UPSIM_INPUT_PHASES, UPSIM_OUTPUT_PHASES. CLI overrides env.
#[derive(Debug, PartialEq)]
struct Config {
    bind: String,
    community: String,
    alarm: bool,
    phases: Phases,
}

fn env_value(
    env: &impl Fn(&str) -> Result<String, VarError>,
    name: &str,
) -> Result<Option<String>, String> {
    match env(name) {
        Ok(v) if v.is_empty() => Err(format!("{name} is empty")),
        Ok(v) => Ok(Some(v)),
        Err(VarError::NotPresent) => Ok(None),
        Err(VarError::NotUnicode(_)) => Err(format!("{name} is not valid Unicode")),
    }
}

fn phase_arg(name: &str, value: Option<&str>) -> Result<u32, String> {
    match value {
        Some("1") => Ok(1),
        Some("3") => Ok(3),
        _ => Err(format!("{name} must be 1 or 3")),
    }
}

fn bool_arg(name: &str, value: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(format!("{name} must be true/1 or false/0")),
    }
}

fn parse_config(
    args: impl Iterator<Item = String>,
    env: impl Fn(&str) -> Result<String, VarError>,
) -> Result<Config, String> {
    // Env values are validated even when a CLI flag overrides them, so a bad env never hides.
    let mut bind = env_value(&env, "UPSIM_BIND")?.unwrap_or_else(|| "127.0.0.1:1161".to_string());
    let mut community = env_value(&env, "UPSIM_COMMUNITY")?.unwrap_or_else(|| "public".to_string());
    let mut alarm = match env_value(&env, "UPSIM_ALARM")? {
        Some(v) => bool_arg("UPSIM_ALARM", &v)?,
        None => false,
    };
    let mut input = match env_value(&env, "UPSIM_INPUT_PHASES")? {
        Some(v) => phase_arg("UPSIM_INPUT_PHASES", Some(&v))?,
        None => 3,
    };
    let mut output = match env_value(&env, "UPSIM_OUTPUT_PHASES")? {
        Some(v) => phase_arg("UPSIM_OUTPUT_PHASES", Some(&v))?,
        None => 1,
    };
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().ok_or("--bind needs <addr:port>")?,
            "--community" => {
                community = args
                    .next()
                    .filter(|v| !v.is_empty())
                    .ok_or("--community needs a non-empty value")?
            }
            "--alarm" => alarm = true,
            "--input-phases" => input = phase_arg("--input-phases", args.next().as_deref())?,
            "--output-phases" => output = phase_arg("--output-phases", args.next().as_deref())?,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Config {
        bind,
        community,
        alarm,
        phases: Phases::new(input, output, output)?,
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = parse_config(std::env::args().skip(1), |k| std::env::var(k))?;

    // Built-in snmpEngine handler would swallow GETNEXT past the UPS subtree, so disable it.
    let agent = Agent::builder()
        .bind(config.bind)
        .community(config.community)
        .handler(
            oid!(1, 3, 6, 1, 2, 1),
            Arc::new(UpsHandler {
                table: seed(config.alarm, config.phases),
            }),
        )
        .without_builtin_handlers()
        .allow_all_access()
        .spawn()
        .await?;
    println!(
        "upsim listening on {}",
        agent.bound_addresses()[0].local_addr
    );
    agent.join().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(
        pairs: &'a [(&'static str, &'static str)],
    ) -> impl Fn(&str) -> Result<String, VarError> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
                .ok_or(VarError::NotPresent)
        }
    }

    fn args<'a>(xs: &'a [&'a str]) -> impl Iterator<Item = String> + 'a {
        xs.iter().map(|s| s.to_string())
    }

    fn parse(xs: &[&str], pairs: &[(&'static str, &'static str)]) -> Result<Config, String> {
        parse_config(args(xs), env(pairs))
    }

    #[test]
    fn defaults_without_env_or_cli() {
        let c = parse(&[], &[]).unwrap();
        assert_eq!(
            c,
            Config {
                bind: "127.0.0.1:1161".into(),
                community: "public".into(),
                alarm: false,
                phases: Phases::new(3, 1, 1).unwrap()
            }
        );
    }

    #[test]
    fn env_values_are_read() {
        let c = parse(
            &[],
            &[
                ("UPSIM_BIND", "0.0.0.0:9"),
                ("UPSIM_COMMUNITY", "abc"),
                ("UPSIM_ALARM", "TRUE"),
                ("UPSIM_INPUT_PHASES", "1"),
                ("UPSIM_OUTPUT_PHASES", "1"),
            ],
        )
        .unwrap();
        assert_eq!(
            c,
            Config {
                bind: "0.0.0.0:9".into(),
                community: "abc".into(),
                alarm: true,
                phases: Phases::new(1, 1, 1).unwrap()
            }
        );
    }

    #[test]
    fn cli_overrides_env() {
        let c = parse(
            &["--bind", "127.0.0.1:2", "--output-phases", "1"],
            &[("UPSIM_BIND", "127.0.0.1:1"), ("UPSIM_OUTPUT_PHASES", "3")],
        )
        .unwrap();
        assert_eq!(c.bind, "127.0.0.1:2");
        assert_eq!(c.phases, Phases::new(3, 1, 1).unwrap());
    }

    #[test]
    fn alarm_accepts_boolean_spellings() {
        assert!(parse(&[], &[("UPSIM_ALARM", "1")]).unwrap().alarm);
        assert!(!parse(&[], &[("UPSIM_ALARM", "0")]).unwrap().alarm);
        assert!(!parse(&[], &[("UPSIM_ALARM", "false")]).unwrap().alarm);
    }

    #[test]
    fn invalid_env_is_an_error_even_when_cli_overrides_it() {
        assert!(
            parse(&[], &[("UPSIM_INPUT_PHASES", "2")])
                .unwrap_err()
                .contains("UPSIM_INPUT_PHASES")
        );
        assert!(
            parse(&[], &[("UPSIM_ALARM", "abc")])
                .unwrap_err()
                .contains("UPSIM_ALARM")
        );
        assert!(
            parse(&[], &[("UPSIM_BIND", "")])
                .unwrap_err()
                .contains("UPSIM_BIND")
        );
        assert!(parse(&["--input-phases", "3"], &[("UPSIM_INPUT_PHASES", "2")]).is_err());
    }

    #[test]
    fn invalid_phase_combination_is_rejected() {
        // env output 3 with CLI input 1 gives 1-3-3
        let err = parse(&["--input-phases", "1"], &[("UPSIM_OUTPUT_PHASES", "3")]).unwrap_err();
        assert!(err.contains("unsupported phases 1-3-3"), "{err}");
    }

    #[test]
    fn community_cli_beats_env_and_empty_is_rejected() {
        let c = parse(&["--community", "x"], &[("UPSIM_COMMUNITY", "abc")]).unwrap();
        assert_eq!(c.community, "x");
        assert!(
            parse(&[], &[("UPSIM_COMMUNITY", "")])
                .unwrap_err()
                .contains("UPSIM_COMMUNITY")
        );
        assert!(parse(&["--community", ""], &[]).is_err());
    }

    #[test]
    fn bypass_flag_is_gone() {
        assert!(
            parse(&["--bypass-phases", "1"], &[])
                .unwrap_err()
                .contains("unknown argument")
        );
    }
}
