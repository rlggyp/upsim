use async_snmp::agent::Agent;
use async_snmp::oid;
use std::env::VarError;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tokio::sync::watch;
use upsim::web::{WebState, router};
use upsim::{Settings, Shared, UpsHandler};

// Usage: upsim [--bind <addr:port>] [--web-bind <addr:port>]
// Env fallbacks: UPSIM_BIND, UPSIM_WEB_BIND. CLI overrides env.
#[derive(Debug, PartialEq)]
struct Config {
    bind: String,
    web_bind: SocketAddr,
}

fn env_value(
    env: impl Fn(&str) -> Result<String, VarError>,
    name: &str,
) -> Result<Option<String>, String> {
    match env(name) {
        Ok(v) if v.is_empty() => Err(format!("{name} is empty")),
        Ok(v) => Ok(Some(v)),
        Err(VarError::NotPresent) => Ok(None),
        Err(VarError::NotUnicode(_)) => Err(format!("{name} is not valid Unicode")),
    }
}

fn parse_config(
    args: impl Iterator<Item = String>,
    env: impl Fn(&str) -> Result<String, VarError>,
) -> Result<Config, String> {
    // Env values are validated even when a CLI flag overrides them, so a bad env never hides.
    let mut bind = env_value(&env, "UPSIM_BIND")?.unwrap_or_else(|| "127.0.0.1:1161".to_string());
    let mut web_bind =
        env_value(&env, "UPSIM_WEB_BIND")?.unwrap_or_else(|| "127.0.0.1:12000".to_string());
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().ok_or("--bind needs <addr:port>")?,
            "--web-bind" => web_bind = args.next().ok_or("--web-bind needs <addr:port>")?,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let web_bind = web_bind
        .parse()
        .map_err(|e| format!("invalid web bind address: {e}"))?;
    Ok(Config { bind, web_bind })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = parse_config(std::env::args().skip(1), |k| std::env::var(k))?;
    if !config.web_bind.ip().is_loopback() {
        eprintln!(
            "warning: web UI on {} has no login; anyone who can reach it can change the agent",
            config.web_bind
        );
    }

    let started = Instant::now();
    let shared = Arc::new(RwLock::new(Shared::with(Settings::default())?));
    let (community_tx, mut community_rx) = watch::channel(Settings::default().community);

    let listener = tokio::net::TcpListener::bind(config.web_bind).await?;
    println!("upsim web UI on http://{}", listener.local_addr()?);
    let web = WebState {
        shared: shared.clone(),
        started,
        community: community_tx,
    };
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router(web)).await {
            eprintln!("web UI stopped: {e}");
            std::process::exit(1);
        }
    });

    // The SNMP community is fixed when the agent is built, so a change restarts the agent.
    loop {
        let community = community_rx.borrow_and_update().clone();
        // Built-in snmpEngine handler would swallow GETNEXT past the UPS subtree, so disable it.
        let agent = Agent::builder()
            .bind(config.bind.clone())
            .community(community)
            .handler(
                oid!(1, 3, 6, 1, 2, 1),
                Arc::new(UpsHandler {
                    shared: shared.clone(),
                    started,
                }),
            )
            .without_builtin_handlers()
            .allow_all_access()
            .spawn()
            .await?;
        println!(
            "upsim SNMP listening on {}",
            agent.bound_addresses()[0].local_addr
        );
        community_rx.changed().await?;
        agent.shutdown().await?;
    }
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
        assert_eq!(
            parse(&[], &[]).unwrap(),
            Config {
                bind: "127.0.0.1:1161".into(),
                web_bind: "127.0.0.1:12000".parse().unwrap(),
            }
        );
    }

    #[test]
    fn env_is_read_and_cli_overrides_it() {
        let c = parse(
            &[],
            &[
                ("UPSIM_BIND", "0.0.0.0:9"),
                ("UPSIM_WEB_BIND", "127.0.0.1:13000"),
            ],
        )
        .unwrap();
        assert_eq!(c.bind, "0.0.0.0:9");
        assert_eq!(c.web_bind, "127.0.0.1:13000".parse().unwrap());
        let c = parse(&["--bind", "127.0.0.1:2"], &[("UPSIM_BIND", "127.0.0.1:1")]).unwrap();
        assert_eq!(c.bind, "127.0.0.1:2");
    }

    #[test]
    fn invalid_values_are_errors_even_when_cli_overrides() {
        assert!(
            parse(&[], &[("UPSIM_WEB_BIND", "nope")])
                .unwrap_err()
                .contains("invalid web bind")
        );
        assert!(parse(&["--web-bind", "nope"], &[]).is_err());
        assert!(
            parse(&[], &[("UPSIM_BIND", "")])
                .unwrap_err()
                .contains("UPSIM_BIND")
        );
        assert!(parse(&["--bind", "127.0.0.1:2"], &[("UPSIM_BIND", "")]).is_err());
    }

    #[test]
    fn removed_flags_and_env_are_not_accepted_as_flags() {
        for flag in [
            "--alarm",
            "--community",
            "--input-phases",
            "--output-phases",
            "--bypass-phases",
        ] {
            assert!(
                parse(&[flag, "1"], &[])
                    .unwrap_err()
                    .contains("unknown argument"),
                "{flag}"
            );
        }
    }

    #[test]
    fn missing_values_are_errors() {
        assert!(parse(&["--bind"], &[]).is_err());
        assert!(parse(&["--web-bind"], &[]).is_err());
    }
}
