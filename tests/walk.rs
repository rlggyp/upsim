use async_snmp::agent::{Agent, RunningAgent};
use async_snmp::{Auth, Client, Oid, Value, VarBind, oid};
use std::sync::Arc;
use std::time::Duration;
use upsim::{Phases, UpsHandler, seed};

const DEFAULT_OIDS: usize = 48; // default input 3, output 1, bypass 1 (no --alarm)

async fn spawn(alarm: bool, phases: Phases) -> (RunningAgent, std::net::SocketAddr) {
    let agent = Agent::builder()
        .bind("127.0.0.1:0")
        .community("public")
        .handler(
            oid!(1, 3, 6, 1, 2, 1),
            Arc::new(UpsHandler {
                table: seed(alarm, phases),
            }),
        )
        .without_builtin_handlers()
        .allow_all_access()
        .spawn()
        .await
        .unwrap();
    let addr = agent.bound_addresses()[0].local_addr;
    (agent, addr)
}

fn default_phases() -> Phases {
    Phases::new(3, 1, 1).unwrap()
}

fn ups_root() -> Oid {
    oid!(1, 3, 6, 1, 2, 1, 33)
}

/// Row indices present under a column prefix, e.g. `1.3.6.1.2.1.33.1.4.4.1.2`.
fn row_indices(vbs: &[VarBind], column: &str) -> Vec<u32> {
    let col = Oid::parse(column).unwrap();
    vbs.iter()
        .filter(|vb| vb.oid.starts_with(&col))
        .map(|vb| {
            vb.oid
                .to_string()
                .rsplit('.')
                .next()
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect()
}

#[tokio::test]
async fn getnext_walk_is_strictly_ordered_and_complete() {
    let (_agent, addr) = spawn(false, default_phases()).await;
    let client = Client::builder(addr, Auth::v2c("public"))
        .connect()
        .await
        .unwrap();
    // timeout guards against an infinite GETNEXT loop
    let vbs: Vec<VarBind> = tokio::time::timeout(
        Duration::from_secs(10),
        client.walk_getnext(ups_root()).unwrap().collect(),
    )
    .await
    .expect("walk timed out")
    .unwrap();
    assert_eq!(vbs.len(), DEFAULT_OIDS);
    for pair in vbs.windows(2) {
        assert!(
            pair[0].oid < pair[1].oid,
            "not strictly increasing: {:?} >= {:?}",
            pair[0].oid,
            pair[1].oid
        );
    }
    assert!(vbs.iter().all(|vb| vb.oid.starts_with(&ups_root())));
}

#[tokio::test]
async fn phase_combinations_have_expected_size_and_consistent_tables() {
    // (input, output, bypass, OID count without alarm, with alarm) from plan 003 §2
    let cases = [(1, 1, 1, 44, 46), (3, 1, 1, 48, 50), (3, 3, 3, 58, 60)];
    for (input, output, bypass, expected, expected_alarm) in cases {
        for (alarm, expected) in [(false, expected), (true, expected_alarm)] {
            let (_agent, addr) = spawn(alarm, Phases::new(input, output, bypass).unwrap()).await;
            let client = Client::builder(addr, Auth::v2c("public"))
                .connect()
                .await
                .unwrap();
            let vbs: Vec<VarBind> = tokio::time::timeout(
                Duration::from_secs(10),
                client.walk_getnext(ups_root()).unwrap().collect(),
            )
            .await
            .expect("walk timed out")
            .unwrap();
            let label = format!("({input},{output},{bypass}) alarm={alarm}");
            assert_eq!(vbs.len(), expected, "{label}");
            for pair in vbs.windows(2) {
                assert!(
                    pair[0].oid < pair[1].oid,
                    "{label}: not strictly increasing"
                );
            }
            // NumLines equals the number of rows, and row indices are 1..=N with no gaps
            for (num_lines, column, n) in [
                (
                    oid!(1, 3, 6, 1, 2, 1, 33, 1, 3, 2, 0),
                    "1.3.6.1.2.1.33.1.3.3.1.2",
                    input,
                ),
                (
                    oid!(1, 3, 6, 1, 2, 1, 33, 1, 4, 3, 0),
                    "1.3.6.1.2.1.33.1.4.4.1.2",
                    output,
                ),
                (
                    oid!(1, 3, 6, 1, 2, 1, 33, 1, 5, 2, 0),
                    "1.3.6.1.2.1.33.1.5.3.1.2",
                    bypass,
                ),
            ] {
                let r = client.get(&num_lines).await.unwrap();
                assert_eq!(
                    r.varbinds[0].value,
                    Value::Integer(n as i32),
                    "{label} {num_lines:?}"
                );
                assert_eq!(
                    row_indices(&vbs, column),
                    (1..=n).collect::<Vec<_>>(),
                    "{label} {column}"
                );
            }
        }
    }
}

#[test]
fn phases_new_rejects_everything_but_the_three_ups_combinations() {
    for (i, o, b) in [
        (1, 3, 3),
        (1, 3, 1),
        (1, 1, 3),
        (3, 1, 3),
        (3, 3, 1),
        (2, 1, 1),
        (3, 2, 2),
    ] {
        assert!(
            Phases::new(i, o, b).is_err(),
            "({i},{o},{b}) should be rejected"
        );
    }
    assert!(
        Phases::new(3, 3, 1)
            .unwrap_err()
            .contains("unsupported phases 3-3-1")
    );
}

#[tokio::test]
async fn three_phase_output_load_is_per_line() {
    let (_agent, addr) = spawn(false, Phases::new(3, 3, 3).unwrap()).await;
    let client = Client::builder(addr, Auth::v2c("public"))
        .connect()
        .await
        .unwrap();
    for (line, pct) in [(1, 37), (2, 34), (3, 39)] {
        let r = client
            .get(&oid!(1, 3, 6, 1, 2, 1, 33, 1, 4, 4, 1, 5, line))
            .await
            .unwrap();
        assert_eq!(r.varbinds[0].value, Value::Integer(pct), "line {line}");
    }
}

#[tokio::test]
async fn bulk_walk_matches_getnext_walk() {
    let (_agent, addr) = spawn(false, default_phases()).await;
    let client = Client::builder(addr, Auth::v2c("public"))
        .connect()
        .await
        .unwrap();
    let next: Vec<Oid> = client
        .walk_getnext(ups_root())
        .unwrap()
        .collect()
        .await
        .unwrap()
        .into_iter()
        .map(|vb| vb.oid)
        .collect();
    let bulk: Vec<Oid> = client
        .bulk_walk(ups_root(), 7)
        .unwrap()
        .collect()
        .await
        .unwrap()
        .into_iter()
        .map(|vb| vb.oid)
        .collect();
    assert_eq!(bulk, next);
}

#[tokio::test]
async fn alarm_flag_adds_two_rows_and_sets_present() {
    let (_agent, addr) = spawn(true, default_phases()).await;
    let client = Client::builder(addr, Auth::v2c("public"))
        .connect()
        .await
        .unwrap();
    let walked = client
        .walk_getnext(ups_root())
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(walked.len(), DEFAULT_OIDS + 2);
    let present = client
        .get(&oid!(1, 3, 6, 1, 2, 1, 33, 1, 6, 1, 0))
        .await
        .unwrap();
    assert_eq!(present.varbinds[0].value, Value::Gauge32(1));
}

#[tokio::test]
async fn get_is_exact_and_rejects_unserved_oids() {
    let (_agent, addr) = spawn(false, default_phases()).await;
    let client = Client::builder(addr, Auth::v2c("public"))
        .connect()
        .await
        .unwrap();
    let charge = client
        .get(&oid!(1, 3, 6, 1, 2, 1, 33, 1, 2, 4, 0))
        .await
        .unwrap();
    assert_eq!(charge.varbinds[0].value, Value::Integer(100));
    // optional (upsBatteryTemperature), index column (upsAlarmId.1), private enterprise, input line 4 (only 3 served)
    for missing in [
        oid!(1, 3, 6, 1, 2, 1, 33, 1, 2, 7, 0),
        oid!(1, 3, 6, 1, 2, 1, 33, 1, 6, 2, 1, 1, 1),
        oid!(1, 3, 6, 1, 4, 1, 1, 0),
        oid!(1, 3, 6, 1, 2, 1, 33, 1, 3, 3, 1, 2, 4),
    ] {
        let r = client.get(&missing).await.unwrap();
        assert_eq!(r.varbinds[0].value, Value::NoSuchObject, "{missing:?}");
    }
}

#[tokio::test]
async fn wrong_community_gets_no_answer() {
    let (_agent, addr) = spawn(false, default_phases()).await;
    let client = Client::builder(addr, Auth::v2c("wrong"))
        .request_timeout(Duration::from_millis(300))
        .connect()
        .await
        .unwrap();
    assert!(
        client
            .get(&oid!(1, 3, 6, 1, 2, 1, 33, 1, 2, 4, 0))
            .await
            .is_err()
    );
}
