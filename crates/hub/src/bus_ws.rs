//! The browser event bus WebSocket (docs/designs/hub-event-bus-2026-12-07.md, sections 3, 4
//! and 8, T4): GET /api/v0/bus. The upgrade runs locked_session VERBATIM (503 / 401 / 403
//! second_factor_required) and requires an Origin header PRESENT AND EQUAL to the public
//! origin (a browser-only channel - unlike /tunnel, which rejects any Origin). The account is
//! bound from the resolved session, never from a frame.
//!
//! One task per connection: a send loop drains the byte-budgeted queue, the broadcast receiver
//! delivers filtered events (a lag or a full queue marks a debounced resync), the uplink reads
//! subscribe / unsubscribe / ping (rate-limited), and a 20s WS PING with a two-missed-pong
//! deadline reclaims a dead browser. A subscribe registers the receiver first (at connection
//! start), reads the snapshot, sends snapshot.begin / records / snapshot.end, then the buffered
//! deltas flow with the snapshot dedupe. The connection is registered under its session hash:
//! kick_session closes it, and the expiry sweep (at most 5s) re-resolves the FULL LiveSession
//! (the factor flag included). A grant revoke filters one machine; the bus stays open.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::accounts::Accounts;
use crate::audit;
use crate::bus::{self, Bus, ConnId, MachineFilter, OutFrame, SubKey, SubState, Topic, Uplink, CONNS_GLOBAL, CONNS_PER_ACCOUNT, SAMPLE_BYTES, SUBSCRIBE_RATE_PER_SEC, UPLINK_MAX_BYTES};
use crate::hub::Hub;
use crate::router::{api_error, cookie_value, locked_session, origin_not_allowed, AppState};
use crate::sessions::{self, LiveSession};
use crate::traffic_sampler::Sampler;
use crate::tunnel::registry::Tunnels;
use crate::tunnel::relay;

/// The WS PING interval and the missed-pong deadline (the conn.rs pattern): two missed pongs
/// reclaim the connection (the worst case about 60s with the 20s interval).
const PING_INTERVAL: Duration = Duration::from_secs(20);
const MAX_MISSED_PONGS: u32 = 2;
/// The resync signal is checked often enough to emit within a quarter second of being due.
const RESYNC_CHECK: Duration = Duration::from_millis(250);
/// One binary snapshot frame carries at most this many bytes (several frames for a big ring).
const SNAPSHOT_CHUNK: usize = 32 * 1024;

/// GET /api/v0/bus: the upgrade gate. Origin present-and-equal, then locked_session verbatim,
/// then the connection caps; the account id comes from the session only.
pub(crate) async fn bus_ws(State(state): State<AppState>, ConnectInfo(_peer): ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let Some(sent) = headers.get(header::ORIGIN).and_then(|value| value.to_str().ok()) else {
        return api_error(StatusCode::FORBIDDEN, "origin_not_allowed", "the bus requires an Origin header naming the Hub's public origin", None);
    };
    if sent != state.origin.url() {
        return origin_not_allowed(sent, &state.origin);
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let bus = state.hub.tunnels().bus();
    if bus.conn_count() >= CONNS_GLOBAL || bus.account_conn_count(live.account_id) >= CONNS_PER_ACCOUNT {
        return api_error(StatusCode::SERVICE_UNAVAILABLE, "bus_busy", "the bus is at its connection cap", None);
    }
    // locked_session resolved a cookie; hash it for the connection registry (the value never
    // stays in the bus).
    let session_hash = cookie_value(&headers).map(|value| sessions::token_hash(&value)).unwrap_or([0u8; 32]);
    upgrade
        .max_message_size(UPLINK_MAX_BYTES)
        .max_frame_size(UPLINK_MAX_BYTES)
        .on_upgrade(move |socket| run(socket, state, accounts, live, session_hash))
}

type WsSink = SplitSink<WebSocket, Message>;
type WsStream = SplitStream<WebSocket>;

/// The connection task. Returns when the socket closes, the session ends, or the keepalive
/// deadline passes; the registration and the receiver are released on the way out.
async fn run(socket: WebSocket, state: AppState, accounts: Arc<Accounts>, live: LiveSession, session_hash: [u8; 32]) {
    let bus = state.hub.tunnels().bus();
    let tunnels = state.hub.tunnels().clone();
    let sampler = state.hub.tunnels().sampler();
    let account_id = live.account_id;
    let (out, mut out_rx) = bus::send_queue();
    let conn = match bus.register(account_id, session_hash, live.expires_at_ms, out.clone()) {
        Ok(conn) => conn,
        Err(_) => return, // a cap raced between the gate and the register: drop the socket
    };
    // The receiver is registered FIRST: every event from now on is buffered in the channel
    // while a snapshot reads, then delivered with the snapshot dedupe.
    let mut broadcast_rx = bus.receiver(account_id);
    let (mut sink, mut stream) = socket.split();
    let mut subscribe_times: VecDeque<u64> = VecDeque::new();
    let mut awaiting_pong = false;
    let mut missed_pongs: u32 = 0;
    let mut keepalive = tokio::time::interval(PING_INTERVAL);
    keepalive.tick().await; // the first tick is immediate: the first PING is one interval in
    let mut resync_tick = tokio::time::interval(RESYNC_CHECK);
    resync_tick.tick().await;

    loop {
        tokio::select! {
            frame = out_rx.recv() => {
                let Some(frame) = frame else { break };
                let bytes = frame_bytes(&frame);
                let (message, closing) = match frame {
                    OutFrame::Text(text) => (Message::Text(text.into()), false),
                    OutFrame::Binary(data) => (Message::Binary(data.into()), false),
                    OutFrame::Close { code, reason } => (Message::Close(Some(CloseFrame { code, reason: reason.into() })), true),
                };
                if sink.send(message).await.is_err() { break }
                out.written(bytes);
                if closing { break }
            }
            event = broadcast_rx.recv() => {
                match event {
                    Ok(event) => {
                        for frame in bus.deliver(conn, &event) {
                            if !out.try_send(frame) {
                                mark_all_resync(&bus, conn);
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => mark_all_resync(&bus, conn),
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            message = stream.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        handle_uplink(&text, conn, &bus, &tunnels, &sampler, &accounts, account_id, state.hub.now_ms(), &mut subscribe_times, &mut sink).await;
                    }
                    Some(Ok(Message::Binary(_))) => {
                        let _ = sink.send(Message::Text(json!({ "t": "error", "code": "invalid_request", "message": "the uplink is text only" }).to_string().into())).await;
                    }
                    Some(Ok(Message::Pong(_))) => { awaiting_pong = false; missed_pongs = 0; }
                    Some(Ok(Message::Ping(_))) => { /* the codec answers a PONG itself */ }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                }
            }
            _ = keepalive.tick() => {
                if awaiting_pong { missed_pongs += 1; } else { missed_pongs = 0; }
                if missed_pongs >= MAX_MISSED_PONGS {
                    let _ = sink.send(Message::Close(Some(CloseFrame { code: axum::extract::ws::close_code::POLICY, reason: "keepalive timeout".into() }))).await;
                    break;
                }
                if sink.send(Message::Ping(Vec::new().into())).await.is_err() { break }
                awaiting_pong = true;
            }
            _ = resync_tick.tick() => {
                // The resync signal goes straight to the socket: it must reach the browser even
                // when the send queue is full of the stale frames it tells the browser to replace.
                if let Some(signal) = bus.take_resync(conn, state.hub.now_ms()) {
                    if sink.send(Message::Text(signal.to_string().into())).await.is_err() { break }
                }
            }
        }
    }
    bus.unregister(conn);
    // broadcast_rx and out_rx drop here: the receiver is released, the producers' try_send fails.
}

fn frame_bytes(frame: &OutFrame) -> usize {
    match frame {
        OutFrame::Text(text) => text.len(),
        OutFrame::Binary(data) => data.len(),
        OutFrame::Close { reason, .. } => reason.len(),
    }
}

fn mark_all_resync(bus: &Bus, conn: ConnId) {
    let topics: Vec<Topic> = bus.subscriptions(conn).iter().map(|key| key.topic).collect();
    bus.mark_resync(conn, &topics);
}

/// One uplink frame: parse, rate-limit, authorize, and act. Errors are answered as an error
/// envelope (the connection stays open); the snapshot frames go straight to the socket so a
/// big snapshot never truncates against the live queue's byte budget.
#[allow(clippy::too_many_arguments)]
async fn handle_uplink(text: &str, conn: ConnId, bus: &Bus, tunnels: &Tunnels, sampler: &Arc<Sampler>, accounts: &Arc<Accounts>, account_id: i64, now_ms: u64, subscribe_times: &mut VecDeque<u64>, sink: &mut WsSink) {
    let op = match bus::parse_uplink(text) {
        Ok(op) => op,
        Err(e) => {
            let _ = sink.send(Message::Text(json!({ "t": "error", "code": e.code, "message": e.message }).to_string().into())).await;
            return;
        }
    };
    match op {
        Uplink::Ping => {
            let _ = sink.send(Message::Text(json!({ "t": "pong" }).to_string().into())).await;
        }
        Uplink::Unsubscribe { id, keys } => {
            let gone = bus.unsubscribe(conn, &keys);
            let topics: Vec<&str> = gone.iter().map(|t| t.as_str()).collect();
            let _ = sink.send(Message::Text(json!({ "t": "unsubscribed", "id": id, "topics": topics }).to_string().into())).await;
        }
        Uplink::Subscribe { id, keys } => {
            // The subscribe rate: at most 10 ops per rolling second per connection.
            while subscribe_times.front().is_some_and(|t| now_ms.saturating_sub(*t) >= 1_000) {
                subscribe_times.pop_front();
            }
            if subscribe_times.len() >= SUBSCRIBE_RATE_PER_SEC {
                let _ = sink.send(Message::Text(json!({ "t": "error", "id": id, "code": "rate_limited", "message": "at most 10 subscribe ops per second" }).to_string().into())).await;
                return;
            }
            subscribe_times.push_back(now_ms);
            // The machine filter is authorized against the account's own scope before any
            // subscription registers (a foreign machine id is refused).
            let scope = bus::machine_scope(Some(accounts.pool()), tunnels, account_id).await;
            for key in &keys {
                if let Err(code) = bus::authorize_machine(&key.machine, &scope) {
                    let _ = sink.send(Message::Text(json!({ "t": "error", "id": id, "code": code, "message": "the machine is not one of the account's own" }).to_string().into())).await;
                    return;
                }
            }
            let wants_traffic = keys.iter().any(|key| key.topic == Topic::Traffic);
            let slots = if wants_traffic { bus.assign_slots(conn, &sampler.machines(account_id)) } else { std::collections::HashMap::new() };
            let topics: Vec<&str> = keys.iter().map(|key| key.topic.as_str()).collect();
            let slots_json: serde_json::Map<String, Value> = slots.iter().map(|(m, s)| (m.clone(), json!(s))).collect();
            let _ = sink.send(Message::Text(json!({ "t": "subscribed", "id": id, "topics": topics, "slots": slots_json }).to_string().into())).await;
            for key in &keys {
                match key.topic {
                    Topic::Presence => snapshot_presence(conn, bus, tunnels, accounts, account_id, now_ms, key, sink).await,
                    Topic::Traffic => snapshot_traffic(conn, bus, sampler, account_id, now_ms, key, &slots, sink).await,
                    Topic::Activity => snapshot_activity(conn, bus, accounts, account_id, now_ms, key, sink).await,
                }
            }
        }
    }
}

/// The presence snapshot: the SAME machines list the REST route answers (non-revoked grants
/// including expired, plus the account's own pending joins).
async fn snapshot_presence(conn: ConnId, bus: &Bus, tunnels: &Tunnels, accounts: &Arc<Accounts>, account_id: i64, now_ms: u64, key: &SubKey, sink: &mut WsSink) {
    let rows = match relay::machines_snapshot(accounts, tunnels, account_id, now_ms).await {
        Ok(rows) => rows,
        Err(refusal) => {
            let _ = sink.send(Message::Text(json!({ "t": "error", "code": "internal", "message": "the machines snapshot could not be read" }).to_string().into())).await;
            let _ = refusal;
            return;
        }
    };
    let keys: std::collections::HashSet<String> = rows.iter().map(|row| row_id(row).to_ascii_lowercase()).collect();
    bus.subscribe(conn, key.clone(), SubState { snapshot_at_ms: now_ms, keys, traffic_ts_ms: 0 });
    let _ = sink.send(Message::Text(json!({ "t": "snapshot.begin", "topic": "presence" }).to_string().into())).await;
    for row in &rows {
        let value = serde_json::to_value(row).unwrap_or(Value::Null);
        let _ = sink.send(Message::Text(json!({ "t": "machine.row", "row": value }).to_string().into())).await;
    }
    let _ = sink.send(Message::Text(json!({ "t": "snapshot.end", "topic": "presence" }).to_string().into())).await;
}

/// The id of a machines-list row (the snapshot dedupe key), read off its serialized form.
fn row_id(row: &relay::MachineView) -> String {
    serde_json::to_value(row).ok().and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned)).unwrap_or_default()
}

/// The traffic snapshot: the ring points as concatenated binary samples (the aggregate first,
/// then each machine), chunked under the frame budget.
async fn snapshot_traffic(conn: ConnId, bus: &Bus, sampler: &Arc<Sampler>, account_id: i64, now_ms: u64, key: &SubKey, slots: &std::collections::HashMap<String, u8>, sink: &mut WsSink) {
    let samples = match &key.machine {
        MachineFilter::All => sampler.rings_all(account_id),
        MachineFilter::Only(m) => sampler.ring(account_id, Some(m)),
    };
    let traffic_ts_ms = samples.iter().map(|s| s.ts_ms).max().unwrap_or(0);
    bus.subscribe(conn, key.clone(), SubState { snapshot_at_ms: now_ms, keys: std::collections::HashSet::new(), traffic_ts_ms });
    let _ = sink.send(Message::Text(json!({ "t": "snapshot.begin", "topic": "traffic" }).to_string().into())).await;
    let mut chunk: Vec<u8> = Vec::new();
    for sample in &samples {
        let (kind, slot) = match &sample.machine_id {
            None => (0u8, 0u8),
            Some(m) => match slots.get(&m.to_ascii_lowercase()) {
                Some(slot) => (1u8, *slot),
                None => continue,
            },
        };
        chunk.extend_from_slice(&bus::encode_sample(kind, slot, sample));
        if chunk.len() >= SNAPSHOT_CHUNK {
            let _ = sink.send(Message::Binary(std::mem::take(&mut chunk).into())).await;
        }
    }
    if !chunk.is_empty() {
        let _ = sink.send(Message::Binary(chunk.into())).await;
    }
    let _ = sink.send(Message::Text(json!({ "t": "snapshot.end", "topic": "traffic" }).to_string().into())).await;
}

/// The activity snapshot: the account's own recent records (the list_own page), each as the
/// whitelisted, IP-masked envelope the push uses.
async fn snapshot_activity(conn: ConnId, bus: &Bus, accounts: &Arc<Accounts>, account_id: i64, now_ms: u64, key: &SubKey, sink: &mut WsSink) {
    let page = match audit::list_own(accounts.pool(), account_id, None, 50).await {
        Ok(page) => page,
        Err(_) => {
            let _ = sink.send(Message::Text(json!({ "t": "error", "code": "internal", "message": "the activity snapshot could not be read" }).to_string().into())).await;
            return;
        }
    };
    let keys: std::collections::HashSet<String> = page.events.iter().map(|record| record.id.to_string()).collect();
    bus.subscribe(conn, key.clone(), SubState { snapshot_at_ms: now_ms, keys, traffic_ts_ms: 0 });
    let _ = sink.send(Message::Text(json!({ "t": "snapshot.begin", "topic": "activity" }).to_string().into())).await;
    for record in &page.events {
        let envelope = audit::activity_envelope(record, account_id);
        let _ = sink.send(Message::Text(envelope.to_string().into())).await;
    }
    let _ = sink.send(Message::Text(json!({ "t": "snapshot.end", "topic": "activity" }).to_string().into())).await;
}

/// The expiry sweep (at most every 5s), shared by main.rs and the test rig: the live streams
/// whose sign-in or access ended close, and the bus connections re-resolve the FULL LiveSession
/// (a factor turned off, an expired or revoked session closes the socket).
pub async fn expiry_sweep(hub: Arc<Hub>, accounts: Option<Arc<Accounts>>) {
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    loop {
        interval.tick().await;
        let now_ms = hub.now_ms();
        let pool = hub.store().pool().cloned();
        hub.tunnels().expire_streams(pool.as_ref(), now_ms).await;
        hub.tunnels().bus().expire_connections(accounts.as_deref(), now_ms).await;
    }
}
