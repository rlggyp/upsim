use async_snmp::agent::Agent;
use async_snmp::{Auth, Client, Value, oid};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use upsim::web::{WebState, router};
use upsim::{Settings, Shared, UpsHandler};

/// Minimal HTTP/1.1 client, so the test needs no extra crate.
async fn http(addr: std::net::SocketAddr, method: &str, path: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).await.unwrap();
    let code = buf.split_whitespace().nth(1).unwrap().parse().unwrap();
    (code, buf.split("\r\n\r\n").nth(1).unwrap_or("").to_string())
}

/// Starts an SNMP agent and a web UI that share one state, like `main` does.
async fn start() -> (
    std::net::SocketAddr,
    std::net::SocketAddr,
    watch::Receiver<String>,
) {
    let started = Instant::now();
    let shared = Arc::new(RwLock::new(Shared::with(Settings::default()).unwrap()));
    let (tx, rx) = watch::channel("public".to_string());
    let agent = Agent::builder()
        .bind("127.0.0.1:0")
        .community("public")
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
        .await
        .unwrap();
    let snmp = agent.bound_addresses()[0].local_addr;
    std::mem::forget(agent); // keep the agent running for the test
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let web = listener.local_addr().unwrap();
    let app = router(WebState {
        shared,
        started,
        community: tx,
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (web, snmp, rx)
}

#[tokio::test]
async fn put_changes_the_snmp_answer() {
    let (web, snmp, _) = start().await;
    let (code, _) = http(
        web,
        "PUT",
        "/api/state",
        &serde_json::json!({
            "phases": {"input": 3, "output": 1, "bypass": 1},
            "input_voltage": {"min": 230, "max": 230},
            "input_frequency": {"min": 500, "max": 500},
            "output_voltage": {"min": 230, "max": 230},
            "output_frequency": {"min": 500, "max": 500},
            "output_load": {"min": 60, "max": 60},
            "output_source": 4,
            "bypass_voltage": {"min": 230, "max": 230},
            "bypass_frequency": {"min": 500, "max": 500},
            "battery_status": 2,
            "battery_charge": {"min": 100, "max": 100},
            "battery_runtime": {"min": 60, "max": 60},
            "alarms": [],
            "community": "public"
        })
        .to_string(),
    )
    .await;
    assert_eq!(code, 200);
    let client = Client::builder(snmp, Auth::v2c("public"))
        .connect()
        .await
        .unwrap();
    let source = client
        .get(&oid!(1, 3, 6, 1, 2, 1, 33, 1, 4, 1, 0))
        .await
        .unwrap();
    assert_eq!(source.varbinds[0].value, Value::Integer(4));
    let load = client
        .get(&oid!(1, 3, 6, 1, 2, 1, 33, 1, 4, 4, 1, 5, 1))
        .await
        .unwrap();
    assert_eq!(load.varbinds[0].value, Value::Integer(60));
}

#[tokio::test]
async fn invalid_put_is_rejected_and_changes_nothing() {
    let (web, _, _) = start().await;
    let (_, before) = http(web, "GET", "/api/state", "").await;
    let bad_range = r#"{"output_load":{"min":90,"max":10}}"#;
    let (code, msg) = http(web, "PUT", "/api/state", bad_range).await;
    assert!(code >= 400, "range: {code}");
    assert!(!msg.is_empty());
    // unknown field: deny_unknown_fields rejects it
    let (code, _) = http(web, "PUT", "/api/state", r#"{"alarm":true}"#).await;
    assert!(code >= 400, "unknown field: {code}");
    let (_, after) = http(web, "GET", "/api/state", "").await;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&before).unwrap()["settings"],
        serde_json::from_str::<serde_json::Value>(&after).unwrap()["settings"]
    );
}

#[tokio::test]
async fn community_change_is_sent_to_the_supervisor() {
    let (web, _, mut rx) = start().await;
    let mut s = serde_json::to_value(Settings::default()).unwrap();
    s["community"] = "secret".into();
    let (code, _) = http(web, "PUT", "/api/state", &s.to_string()).await;
    assert_eq!(code, 200);
    tokio::time::timeout(Duration::from_secs(2), rx.changed())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*rx.borrow(), "secret");
}

#[tokio::test]
async fn stream_pushes_a_snapshot_without_polling() {
    let (web, _, _) = start().await;
    let mut s = TcpStream::connect(web).await.unwrap();
    s.write_all(b"GET /api/stream HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut text = String::new();
    let mut buf = [0u8; 4096];
    tokio::time::timeout(Duration::from_secs(3), async {
        while !text.contains("data: {") {
            let n = s.read(&mut buf).await.unwrap();
            assert!(n > 0, "stream closed before a snapshot: {text}");
            text.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    })
    .await
    .expect("no snapshot within 3 s");
    assert!(text.contains("text/event-stream"));
}
