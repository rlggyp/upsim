//! Web UI and JSON API: GET/PUT /api/state, and the page at /.

use crate::{Settings, Shared, rows, uptime_cs};
use async_snmp::Value as SnmpValue;
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{
        Html,
        sse::{Event, KeepAlive, Sse},
    },
    routing::get,
};
use futures_util::stream::{self, Stream};
use serde::Serialize;
use std::convert::Infallible;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use std::time::Instant;
use tokio::sync::watch;

#[derive(Clone)]
pub struct WebState {
    pub shared: Arc<RwLock<Shared>>,
    pub started: Instant,
    /// Sends the community after a change; the SNMP supervisor restarts the agent with it.
    pub community: watch::Sender<String>,
}

#[derive(Serialize)]
struct Value {
    name: &'static str,
    value: i64,
}

#[derive(Serialize)]
struct StateJson {
    settings: Settings,
    /// Live numeric values, one entry per served row (per-line values repeat the name).
    values: Vec<Value>,
}

fn snapshot(shared: &Shared, started: Instant) -> StateJson {
    let values = rows(shared, uptime_cs(started), started.elapsed().as_secs() / 5)
        .into_iter()
        .filter_map(|(_, e)| {
            let v = match e.value {
                SnmpValue::Integer(v) => v as i64,
                SnmpValue::Gauge32(v) | SnmpValue::TimeTicks(v) | SnmpValue::Counter32(v) => {
                    v as i64
                }
                _ => return None,
            };
            Some(Value {
                name: e.name,
                value: v,
            })
        })
        .collect();
    StateJson {
        settings: shared.settings.clone(),
        values,
    }
}

async fn index() -> Html<&'static str> {
    Html(include_str!("index.html"))
}

async fn get_state(State(st): State<WebState>) -> Json<StateJson> {
    Json(snapshot(&st.shared.read().unwrap(), st.started))
}

/// Pushes a snapshot right away and then once per second, so the page needs no polling.
async fn stream_state(
    State(st): State<WebState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let events = stream::unfold(true, move |first| {
        let st = st.clone();
        async move {
            if !first {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            let snap = snapshot(&st.shared.read().unwrap(), st.started);
            let event = Event::default().json_data(snap).unwrap_or_default();
            Some((Ok(event), false))
        }
    });
    Sse::new(events).keep_alive(KeepAlive::default())
}

async fn put_state(
    State(st): State<WebState>,
    Json(new): Json<Settings>,
) -> Result<Json<StateJson>, (StatusCode, String)> {
    let mut shared = st.shared.write().unwrap();
    let community_changed = new.community != shared.settings.community;
    let community = new.community.clone();
    shared
        .update(new, uptime_cs(st.started))
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if community_changed {
        let _ = st.community.send(community);
    }
    Ok(Json(snapshot(&shared, st.started)))
}

pub fn router(state: WebState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/state", get(get_state).put(put_state))
        .route("/api/stream", get(stream_state))
        .with_state(state)
}
