use async_snmp::agent::{Agent, RunningAgent};
use async_snmp::{Auth, Client, Oid, Value, VarBind, oid};
use std::sync::Arc;
use std::time::Duration;
use upsim::{UpsHandler, seed};

const UPS_SUBTREE_TESTS: usize = 44; // default (no --alarm) served OIDs under 1.3.6.1.2.1.33

async fn spawn(alarm: bool) -> (RunningAgent, std::net::SocketAddr) {
    let agent = Agent::builder()
        .bind("127.0.0.1:0")
        .community("public")
        .handler(oid!(1, 3, 6, 1, 2, 1), Arc::new(UpsHandler { table: seed(alarm) }))
        .without_builtin_handlers()
        .allow_all_access()
        .spawn()
        .await
        .unwrap();
    let addr = agent.bound_addresses()[0].local_addr;
    (agent, addr)
}

fn ups_root() -> Oid {
    oid!(1, 3, 6, 1, 2, 1, 33)
}

#[tokio::test]
async fn getnext_walk_is_strictly_ordered_and_complete() {
    let (_agent, addr) = spawn(false).await;
    let client = Client::builder(addr, Auth::v2c("public")).connect().await.unwrap();
    // timeout guards against an infinite GETNEXT loop
    let vbs: Vec<VarBind> = tokio::time::timeout(Duration::from_secs(10), client.walk_getnext(ups_root()).unwrap().collect())
        .await
        .expect("walk timed out")
        .unwrap();
    assert_eq!(vbs.len(), UPS_SUBTREE_TESTS);
    for pair in vbs.windows(2) {
        assert!(pair[0].oid < pair[1].oid, "not strictly increasing: {:?} >= {:?}", pair[0].oid, pair[1].oid);
    }
    assert!(vbs.iter().all(|vb| vb.oid.starts_with(&ups_root())));
}

#[tokio::test]
async fn bulk_walk_matches_getnext_walk() {
    let (_agent, addr) = spawn(false).await;
    let client = Client::builder(addr, Auth::v2c("public")).connect().await.unwrap();
    let next: Vec<Oid> = client.walk_getnext(ups_root()).unwrap().collect().await.unwrap().into_iter().map(|vb| vb.oid).collect();
    let bulk: Vec<Oid> = client.bulk_walk(ups_root(), 7).unwrap().collect().await.unwrap().into_iter().map(|vb| vb.oid).collect();
    assert_eq!(bulk, next);
}

#[tokio::test]
async fn alarm_flag_adds_two_rows_and_sets_present() {
    let (_agent, addr) = spawn(true).await;
    let client = Client::builder(addr, Auth::v2c("public")).connect().await.unwrap();
    let walked = client.walk_getnext(ups_root()).unwrap().collect().await.unwrap();
    assert_eq!(walked.len(), UPS_SUBTREE_TESTS + 2);
    let present = client.get(&oid!(1, 3, 6, 1, 2, 1, 33, 1, 6, 1, 0)).await.unwrap();
    assert_eq!(present.varbinds[0].value, Value::Gauge32(1));
}

#[tokio::test]
async fn get_is_exact_and_rejects_unserved_oids() {
    let (_agent, addr) = spawn(false).await;
    let client = Client::builder(addr, Auth::v2c("public")).connect().await.unwrap();
    let charge = client.get(&oid!(1, 3, 6, 1, 2, 1, 33, 1, 2, 4, 0)).await.unwrap();
    assert_eq!(charge.varbinds[0].value, Value::Integer(100));
    // optional (upsBatteryTemperature), index column (upsAlarmId.1), private enterprise
    for missing in [oid!(1, 3, 6, 1, 2, 1, 33, 1, 2, 7, 0), oid!(1, 3, 6, 1, 2, 1, 33, 1, 6, 2, 1, 1, 1), oid!(1, 3, 6, 1, 4, 1, 1, 0)] {
        let r = client.get(&missing).await.unwrap();
        assert_eq!(r.varbinds[0].value, Value::NoSuchObject, "{missing:?}");
    }
}
