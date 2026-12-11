use async_snmp::{Auth, Client, Value, oid};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use upsim::web::{WebState, router};
use upsim::{Settings, Shared, start_agent};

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
    let agent = start_agent("127.0.0.1:0", "public", shared.clone(), started)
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
    let mut s = serde_json::to_value(Settings::default()).unwrap();
    s["output_source"] = 4.into();
    s["output_load"] = serde_json::json!({"min": 60, "max": 60});
    let (code, _) = http(web, "PUT", "/api/state", &s.to_string()).await;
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
    let default = serde_json::to_value(Settings::default()).unwrap();
    // One invalid field per case, each on top of the valid defaults.
    let cases = [
        (
            "phases",
            serde_json::json!({"input": 1, "output": 3, "bypass": 3}),
        ),
        ("output_load", serde_json::json!({"min": 90, "max": 10})),
        (
            "input_voltage",
            serde_json::json!({"min": 230, "max": 1001}),
        ),
        ("battery_runtime", serde_json::json!({"min": 0, "max": 60})),
        ("output_source", 8.into()),
        ("battery_status", 0.into()),
        ("alarms", serde_json::json!(["upsAlarmNope"])),
        ("community", "".into()),
    ];
    for (field, value) in cases {
        let mut s = default.clone();
        s[field] = value;
        let (code, msg) = http(web, "PUT", "/api/state", &s.to_string()).await;
        assert_eq!(code, 400, "{field}");
        assert!(!msg.is_empty(), "{field}: no reason given");
    }
    // unknown field: deny_unknown_fields rejects it
    let mut s = default.clone();
    s["alarm"] = true.into();
    let (code, _) = http(web, "PUT", "/api/state", &s.to_string()).await;
    assert_eq!(code, 422);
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
