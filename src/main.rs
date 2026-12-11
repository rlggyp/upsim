use async_snmp::agent::Agent;
use async_snmp::oid;
use std::sync::Arc;
use upsim::{UpsHandler, seed};

// Usage: upsim [--bind <addr:port>] [--alarm]
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut bind = "127.0.0.1:1161".to_string();
    let mut alarm = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().ok_or("--bind needs <addr:port>")?,
            "--alarm" => alarm = true,
            other => return Err(format!("unknown argument: {other}").into()),
        }
    }

    // Built-in snmpEngine handler would swallow GETNEXT past the UPS subtree, so disable it.
    let agent = Agent::builder()
        .bind(bind)
        .community("public")
        .handler(oid!(1, 3, 6, 1, 2, 1), Arc::new(UpsHandler { table: seed(alarm) }))
        .without_builtin_handlers()
        .allow_all_access()
        .spawn()
        .await?;
    println!("upsim listening on {}", agent.bound_addresses()[0].local_addr);
    agent.join().await?;
    Ok(())
}
