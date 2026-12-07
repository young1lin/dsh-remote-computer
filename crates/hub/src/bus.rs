//! The per-account event bus (docs/designs/hub-event-bus-2026-12-07.md, sections 3 and 8, T3).
//!
//! One tokio broadcast channel per account (keyed by account id, created lazily on first
//! publish or subscribe): a producer publishes to ONE account's channel, so a frame can reach
//! only that account's connections - account scoping by construction, no downstream filter to
//! forget. The connection registry enforces the budgets (per-account 8, global 64), holds each
//! connection's subscription registry keyed (topic, machine-filter), its per-topic delivery
//! sequence numbers and its byte-budgeted send queue, and closes connections by session hash
//! (kick_session) or by the expiry sweep that re-resolves the full LiveSession.
//!
//! The uplink parser accepts exactly subscribe / unsubscribe / ping and rejects every unknown
//! field (a forged accountId can never enter) and every unknown topic. The machine filter is
//! authorized against the account's own scope (non-revoked grants including expired, pending
//! joins, and the machines of its own traffic counters) before a subscription is registered.
//!
//! Budgets (design section 3): broadcast cap 256, per-connection send queue 64 KiB, uplink
//! 4 KiB (enforced by the upgrade), at most 3 topics per subscribe, subscribe rate 10/s
//! (enforced per connection in bus_ws), per-account connections 8, global 64.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};

use crate::hub::CLOSE_SESSION_ENDED;
use crate::tunnel::registry::Tunnels;

/// The broadcast channel capacity of one account: a receiver further behind than this lags
/// and is told to resync (it never blocks a producer or another connection).
pub const BROADCAST_CAP: usize = 256;
/// The byte budget of one connection's send queue (the browser hop's bounded queue).
pub const SEND_QUEUE_BYTES: usize = 64 * 1024;
/// The frame count cap of one connection's send queue (the byte budget is the real bound).
pub const SEND_QUEUE_FRAMES: usize = 256;
/// The largest uplink message (enforced by the WebSocket upgrade's max_message_size).
pub const UPLINK_MAX_BYTES: usize = 4096;
/// The most topics one subscribe op may name.
pub const MAX_TOPICS: usize = 3;
/// The most subscribe ops one connection may send per second.
pub const SUBSCRIBE_RATE_PER_SEC: usize = 10;
/// The most bus connections one account may hold.
pub const CONNS_PER_ACCOUNT: usize = 8;
/// The most bus connections the Hub holds.
pub const CONNS_GLOBAL: usize = 64;
/// A resync signal is sent at most once per this many ms per connection (debounce).
pub const RESYNC_DEBOUNCE_MS: u64 = 1000;
/// The byte length of one binary traffic sample (design 4.2).
pub const SAMPLE_BYTES: usize = 26;
/// The most per-machine slots one connection's traffic subscription assigns (u8, 0 reserved
/// for the account aggregate).
pub const MAX_SLOTS: usize = 255;

/// The three topics of the bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Topic {
    Presence,
    Traffic,
    Activity,
}

impl Topic {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "presence" => Some(Topic::Presence),
            "traffic" => Some(Topic::Traffic),
            "activity" => Some(Topic::Activity),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Topic::Presence => "presence",
            Topic::Traffic => "traffic",
            Topic::Activity => "activity",
        }
    }

    /// The topic an envelope's t names (None for a control or unknown frame: not delivered).
    pub fn of_envelope(t: &str) -> Option<Self> {
        match t {
            "machine.online" | "machine.offline" | "machine.joined" | "machine.confirmed" | "machine.rejected" | "machine.removed" | "machine.left" | "machine.row" | "presence.invalidate" => Some(Topic::Presence),
            "activity.record" => Some(Topic::Activity),
            _ => None,
        }
    }
}

/// The machine filter of a subscription: every machine of the account, or one named machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MachineFilter {
    All,
    Only(String),
}

/// One subscription key: re-subscribing the same (topic, machine) replaces it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SubKey {
    pub topic: Topic,
    pub machine: MachineFilter,
}

/// One traffic sample as the sampler produces it: machine_id None is the account aggregate.
/// wire in/out are the browser hop's WIRE bytes per second; tunnel in/out the tunnel hop's
/// payload bytes per second (design 4.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrafficSample {
    pub machine_id: Option<String>,
    pub ts_ms: u64,
    pub rates: [u32; 4],
}

/// The binary sample layout (design 4.2, little-endian):
/// [u8 kind][u8 slot][u64 ts_ms][u32 wire_in][u32 wire_out][u32 tunnel_in][u32 tunnel_out].
/// kind 0 = the account aggregate (slot 0), kind 1 = a per-machine sample (its assigned slot).
pub fn encode_sample(kind: u8, slot: u8, sample: &TrafficSample) -> [u8; SAMPLE_BYTES] {
    let mut out = [0u8; SAMPLE_BYTES];
    out[0] = kind;
    out[1] = slot;
    out[2..10].copy_from_slice(&sample.ts_ms.to_le_bytes());
    out[10..14].copy_from_slice(&sample.rates[0].to_le_bytes());
    out[14..18].copy_from_slice(&sample.rates[1].to_le_bytes());
    out[18..22].copy_from_slice(&sample.rates[2].to_le_bytes());
    out[22..26].copy_from_slice(&sample.rates[3].to_le_bytes());
    out
}

/// What a producer publishes to one account's channel.
#[derive(Clone, Debug, PartialEq)]
pub enum BusEvent {
    /// A text envelope: an object with t and its fields; the delivery adds the per-topic seq.
    Text(Value),
    /// One traffic sample (the only binary topic).
    Sample(TrafficSample),
}

/// One frame of a connection's send queue.
#[derive(Debug)]
pub enum OutFrame {
    Text(String),
    Binary(Vec<u8>),
    Close { code: u16, reason: String },
}

impl OutFrame {
    fn bytes(&self) -> usize {
        match self {
            OutFrame::Text(text) => text.len(),
            OutFrame::Binary(data) => data.len(),
            OutFrame::Close { reason, .. } => reason.len(),
        }
    }
}

/// A connection's outbound queue with the 64 KiB byte budget: try_send reserves the frame's
/// bytes, written releases them when the socket took the frame (the hub::Outbound pattern).
#[derive(Clone)]
pub struct SendQueue {
    tx: mpsc::Sender<OutFrame>,
    queued: Arc<AtomicUsize>,
}

/// A fresh send queue and the receiver the send loop reads.
pub fn send_queue() -> (SendQueue, mpsc::Receiver<OutFrame>) {
    let (tx, rx) = mpsc::channel(SEND_QUEUE_FRAMES);
    (SendQueue { tx, queued: Arc::new(AtomicUsize::new(0)) }, rx)
}

impl SendQueue {
    /// Queue a frame within the byte budget; false when the queue is full (the caller marks
    /// a resync instead of blocking).
    pub fn try_send(&self, frame: OutFrame) -> bool {
        let bytes = frame.bytes();
        let reserved = self.queued.fetch_update(Ordering::AcqRel, Ordering::Acquire, |q| {
            if q + bytes > SEND_QUEUE_BYTES {
                None
            } else {
                Some(q + bytes)
            }
        });
        if reserved.is_err() {
            return false;
        }
        if self.tx.try_send(frame).is_err() {
            self.queued.fetch_sub(bytes, Ordering::AcqRel);
            return false;
        }
        true
    }

    /// The socket took bytes: release them from the budget.
    pub fn written(&self, bytes: usize) {
        self.queued.fetch_sub(bytes, Ordering::AcqRel);
    }

    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

/// The snapshot state of one subscription: events at or before the snapshot read are deduped
/// by key (presence machineId, activity record id) or by ts (traffic); newer events pass.
#[derive(Clone, Debug, Default)]
pub struct SubState {
    pub snapshot_at_ms: u64,
    pub keys: HashSet<String>,
    pub traffic_ts_ms: u64,
}

struct Conn {
    account_id: i64,
    session_hash: [u8; 32],
    sign_in_ms: u64,
    out: SendQueue,
    subs: HashMap<SubKey, SubState>,
    /// Per-topic delivery sequence numbers (gaps tell the client a drop happened).
    seq: HashMap<Topic, u64>,
    /// Per-machine traffic slots, assigned at the subscribe ack (0 = the aggregate).
    slots: HashMap<String, u8>,
    next_slot: u8,
    /// Topics that need a resync signal (a lag or a full send queue).
    resync: HashSet<Topic>,
    last_resync_ms: u64,
}

/// One registered connection's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConnId(pub u64);

#[derive(Default)]
struct Inner {
    channels: HashMap<i64, broadcast::Sender<Arc<BusEvent>>>,
    conns: HashMap<u64, Conn>,
    next_conn_id: u64,
}

/// The bus. Clones share the channels and the connection registry.
#[derive(Clone, Default)]
pub struct Bus {
    inner: Arc<Mutex<Inner>>,
}

impl Bus {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The account's channel, created on first use.
    pub fn channel(&self, account_id: i64) -> broadcast::Sender<Arc<BusEvent>> {
        self.lock().channels.entry(account_id).or_insert_with(|| broadcast::channel(BROADCAST_CAP).0).clone()
    }

    /// A fresh receiver of the account's channel (registered before any snapshot read).
    pub fn receiver(&self, account_id: i64) -> broadcast::Receiver<Arc<BusEvent>> {
        self.channel(account_id).subscribe()
    }

    /// Publish to ONE account's channel. A channel without receivers drops the event (nobody
    /// is listening); a slow receiver lags on its own and is told to resync.
    pub fn publish(&self, account_id: i64, event: BusEvent) {
        let tx = self.channel(account_id);
        let _ = tx.send(Arc::new(event));
    }

    /// Publish a text envelope to one account.
    pub fn publish_text(&self, account_id: i64, envelope: Value) {
        self.publish(account_id, BusEvent::Text(envelope));
    }

    /// The receivers of an account's channel right now (a test and health measure).
    pub fn receiver_count(&self, account_id: i64) -> usize {
        self.lock().channels.get(&account_id).map(|tx| tx.receiver_count()).unwrap_or(0)
    }

    /// Register a connection under its session hash and sign-in expiry, within the caps.
    /// Err names the refusal code (bus_busy) when a cap is reached.
    pub fn register(&self, account_id: i64, session_hash: [u8; 32], sign_in_ms: u64, out: SendQueue) -> Result<ConnId, &'static str> {
        let mut inner = self.lock();
        if inner.conns.len() >= CONNS_GLOBAL {
            return Err("bus_busy");
        }
        if inner.conns.values().filter(|c| c.account_id == account_id).count() >= CONNS_PER_ACCOUNT {
            return Err("bus_busy");
        }
        let id = inner.next_conn_id;
        inner.next_conn_id += 1;
        inner.conns.insert(id, Conn {
            account_id,
            session_hash,
            sign_in_ms,
            out,
            subs: HashMap::new(),
            seq: HashMap::new(),
            slots: HashMap::new(),
            next_slot: 1,
            resync: HashSet::new(),
            last_resync_ms: 0,
        });
        Ok(ConnId(id))
    }

    /// Release a connection (its task ended): the registry entry goes; the receiver is dropped
    /// by the task itself.
    pub fn unregister(&self, conn: ConnId) {
        self.lock().conns.remove(&conn.0);
    }

    pub fn conn_count(&self) -> usize {
        self.lock().conns.len()
    }

    pub fn account_conn_count(&self, account_id: i64) -> usize {
        self.lock().conns.values().filter(|c| c.account_id == account_id).count()
    }

    /// The account id a connection was bound to at the upgrade (never from a frame).
    pub fn conn_account(&self, conn: ConnId) -> Option<i64> {
        self.lock().conns.get(&conn.0).map(|c| c.account_id)
    }

    /// Close every connection of the session hash (a logout, a disabled or deleted account, a
    /// revoked session): the send queue takes a Close frame and the task ends. Returns how many.
    pub fn kick_session(&self, session_hash: &[u8; 32], reason: &str) -> usize {
        let inner = self.lock();
        let mut closed = 0;
        for conn in inner.conns.values() {
            if &conn.session_hash == session_hash {
                let _ = conn.out.try_send(OutFrame::Close { code: axum::extract::ws::close_code::POLICY, reason: reason.to_owned() });
                closed += 1;
            }
        }
        closed
    }

    /// Close one connection with a code and reason.
    pub fn close_conn(&self, conn: ConnId, code: u16, reason: &str) {
        let inner = self.lock();
        if let Some(c) = inner.conns.get(&conn.0) {
            let _ = c.out.try_send(OutFrame::Close { code, reason: reason.to_owned() });
        }
    }

    /// The expiry sweep (at most every 5s): close the connections whose sign-in expired, and
    /// re-resolve the FULL LiveSession of the rest (the factor flag included: a factor turned
    /// off closes the socket, the factor gate is not a one-time check). Returns how many closed.
    pub async fn expire_connections(&self, accounts: Option<&crate::accounts::Accounts>, now_ms: u64) -> usize {
        let conns: Vec<(u64, [u8; 32], u64)> = self.lock().conns.iter().map(|(id, c)| (*id, c.session_hash, c.sign_in_ms)).collect();
        let mut closed = 0;
        for (id, hash, sign_in_ms) in conns {
            let end = if sign_in_ms <= now_ms {
                Some(CLOSE_SESSION_ENDED)
            } else if let Some(accounts) = accounts {
                match accounts.whoami_hash(&hash).await {
                    Ok(live) if live.second_factor_on() && live.expires_at_ms > now_ms => None,
                    Ok(_) => Some("second factor required"),
                    Err(_) => Some(CLOSE_SESSION_ENDED),
                }
            } else {
                None
            };
            if let Some(reason) = end {
                self.close_conn(ConnId(id), axum::extract::ws::close_code::POLICY, reason);
                closed += 1;
            }
        }
        closed
    }

    /// Register (or replace) a subscription of a connection.
    pub fn subscribe(&self, conn: ConnId, key: SubKey, state: SubState) {
        if let Some(c) = self.lock().conns.get_mut(&conn.0) {
            c.subs.insert(key, state);
        }
    }

    /// Remove the named subscriptions; returns the topics that lost their last subscription.
    pub fn unsubscribe(&self, conn: ConnId, keys: &[SubKey]) -> Vec<Topic> {
        let mut inner = self.lock();
        let Some(c) = inner.conns.get_mut(&conn.0) else { return Vec::new() };
        let mut gone = Vec::new();
        for key in keys {
            if c.subs.remove(key).is_some() && !c.subs.keys().any(|k| k.topic == key.topic) {
                gone.push(key.topic);
            }
        }
        gone
    }

    /// The connection's subscription keys (the resync and snapshot paths read them).
    pub fn subscriptions(&self, conn: ConnId) -> Vec<SubKey> {
        self.lock().conns.get(&conn.0).map(|c| c.subs.keys().cloned().collect()).unwrap_or_default()
    }

    /// Assign the per-machine traffic slots of a connection (the subscribe ack names them):
    /// slot 0 stays the aggregate; a machine already assigned keeps its slot. Returns the map.
    pub fn assign_slots(&self, conn: ConnId, machines: &[String]) -> HashMap<String, u8> {
        let mut inner = self.lock();
        let Some(c) = inner.conns.get_mut(&conn.0) else { return HashMap::new() };
        for machine in machines {
            if c.slots.len() >= MAX_SLOTS {
                break;
            }
            let key = machine.to_ascii_lowercase();
            let next = c.next_slot;
            c.slots.entry(key).or_insert_with(|| {
                c.next_slot = c.next_slot.saturating_add(1);
                next
            });
        }
        c.slots.clone()
    }

    /// A grant revoked: drop the presence subscriptions of that ONE machine on the account's
    /// connections (the bus stays open; the other machine's subscriptions continue). Returns
    /// how many subscriptions were dropped.
    pub fn revoke_machine(&self, account_id: i64, machine_id: &str) -> usize {
        let mut inner = self.lock();
        let key = machine_id.to_ascii_lowercase();
        let mut dropped = 0;
        for conn in inner.conns.values_mut() {
            if conn.account_id != account_id {
                continue;
            }
            let before = conn.subs.len();
            conn.subs.retain(|k, _| !(k.topic == Topic::Presence && matches!(&k.machine, MachineFilter::Only(m) if m.to_ascii_lowercase() == key)));
            dropped += before - conn.subs.len();
        }
        dropped
    }

    /// Mark the topics that need a resync signal (a broadcast lag or a full send queue).
    pub fn mark_resync(&self, conn: ConnId, topics: &[Topic]) {
        if let Some(c) = self.lock().conns.get_mut(&conn.0) {
            c.resync.extend(topics.iter().copied());
        }
    }

    /// The resync signal when one is due (debounced to one per second per connection):
    /// {t:"resync", topics:[...]}; clears the pending topics.
    pub fn take_resync(&self, conn: ConnId, now_ms: u64) -> Option<Value> {
        let mut inner = self.lock();
        let c = inner.conns.get_mut(&conn.0)?;
        if c.resync.is_empty() || now_ms.saturating_sub(c.last_resync_ms) < RESYNC_DEBOUNCE_MS {
            return None;
        }
        let mut topics: Vec<&str> = c.resync.iter().map(|t| t.as_str()).collect();
        topics.sort_unstable();
        c.resync.clear();
        c.last_resync_ms = now_ms;
        Some(json!({ "t": "resync", "topics": topics }))
    }

    /// Build the frames one received event delivers to a connection: the subscription filter,
    /// the snapshot dedupe and the per-topic sequence number, all under one short lock (never
    /// across a socket write). The caller queues the frames and marks a resync when the queue
    /// refuses one.
    pub fn deliver(&self, conn: ConnId, event: &BusEvent) -> Vec<OutFrame> {
        let mut inner = self.lock();
        let Some(c) = inner.conns.get_mut(&conn.0) else { return Vec::new() };
        let mut frames = Vec::new();
        match event {
            BusEvent::Text(value) => {
                let Some(t) = value.get("t").and_then(Value::as_str) else { return Vec::new() };
                let Some(topic) = Topic::of_envelope(t) else { return Vec::new() };
                let machine = value.get("machineId").and_then(Value::as_str).map(str::to_ascii_lowercase);
                let at = value.get("at").and_then(Value::as_u64).or_else(|| value.get("atMs").and_then(Value::as_u64)).unwrap_or(0);
                let dedupe_key = match topic {
                    Topic::Presence => machine.clone(),
                    Topic::Activity => value.get("id").and_then(Value::as_i64).map(|id| id.to_string()),
                    Topic::Traffic => None,
                };
                for (key, state) in c.subs.iter() {
                    if key.topic != topic {
                        continue;
                    }
                    if let MachineFilter::Only(m) = &key.machine {
                        if machine.as_deref() != Some(m.to_ascii_lowercase().as_str()) {
                            continue;
                        }
                    }
                    // An event at or before the snapshot read that the snapshot already carries
                    // is a duplicate; a newer event always passes.
                    if at <= state.snapshot_at_ms {
                        if let Some(k) = &dedupe_key {
                            if state.keys.contains(k) {
                                continue;
                            }
                        }
                    }
                    let seq = c.seq.entry(topic).or_insert(0);
                    *seq += 1;
                    let mut envelope = value.clone();
                    envelope["seq"] = json!(seq);
                    frames.push(OutFrame::Text(envelope.to_string()));
                }
            }
            BusEvent::Sample(sample) => {
                let machine_key = sample.machine_id.as_deref().map(str::to_ascii_lowercase);
                for (key, state) in c.subs.iter() {
                    if key.topic != Topic::Traffic {
                        continue;
                    }
                    let (kind, slot) = match (&key.machine, &machine_key) {
                        (MachineFilter::All, None) => (0u8, 0u8),
                        (MachineFilter::All, Some(m)) => match c.slots.get(m) {
                            Some(slot) => (1u8, *slot),
                            None => continue, // a machine without an assigned slot: the next subscribe names it
                        },
                        (MachineFilter::Only(m), Some(sample_machine)) if m.to_ascii_lowercase() == *sample_machine => match c.slots.get(sample_machine) {
                            Some(slot) => (1u8, *slot),
                            None => continue,
                        },
                        _ => continue,
                    };
                    if sample.ts_ms <= state.traffic_ts_ms {
                        continue; // the snapshot already carries this ts
                    }
                    frames.push(OutFrame::Binary(encode_sample(kind, slot, sample).to_vec()));
                }
            }
        }
        frames
    }
}

/// The machines an account may name in a filter: its non-revoked grants (expired included,
/// the machines list shows them), its pending joins, and the machines of its own traffic
/// counters (own by construction, regardless of grant state - the traffic decision (a)).
/// Lowercased ids. Without PostgreSQL the in-memory grants and counters answer.
pub async fn machine_scope(pool: Option<&sqlx::postgres::PgPool>, tunnels: &Tunnels, account_id: i64) -> HashSet<String> {
    let mut scope = HashSet::new();
    if let Some(pool) = pool {
        if let Ok(grants) = crate::machine_grants::of_account(pool, account_id).await {
            scope.extend(grants.into_iter().map(|g| g.machine_id.to_ascii_lowercase()));
        }
        if let Ok(pending) = crate::machine_join::pending_of_account(pool, account_id).await {
            scope.extend(pending.into_iter().map(|p| p.machine_id.to_ascii_lowercase()));
        }
    } else {
        scope.extend(tunnels.memory_grants_of(account_id).into_iter().map(|(m, _)| m.to_ascii_lowercase()));
    }
    scope.extend(tunnels.traffic().snapshot().into_iter().filter(|row| row.account_id == account_id).map(|row| row.machine_id.to_ascii_lowercase()));
    scope
}

/// Whether a machine filter names a machine of the account's scope (the server-side auth
/// filter; a foreign machine id is refused before the subscription registers).
pub fn authorize_machine(filter: &MachineFilter, scope: &HashSet<String>) -> Result<(), &'static str> {
    match filter {
        MachineFilter::All => Ok(()),
        MachineFilter::Only(m) => {
            if scope.contains(&m.to_ascii_lowercase()) {
                Ok(())
            } else {
                Err("machine_not_allowed")
            }
        }
    }
}

/// One parsed uplink op.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Uplink {
    Subscribe { id: Option<String>, keys: Vec<SubKey> },
    Unsubscribe { id: Option<String>, keys: Vec<SubKey> },
    Ping,
}

/// Why an uplink frame is refused (the error envelope's code and message).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UplinkError {
    pub code: &'static str,
    pub message: String,
}

impl UplinkError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        UplinkError { code, message: message.into() }
    }
}

/// Parse one uplink text frame: exactly subscribe / unsubscribe / ping, every unknown field
/// refused (a forged accountId can never enter), at most 3 topics, a machine filter of "all"
/// or one id. The authorization of the machine filter is separate (authorize_machine).
pub fn parse_uplink(text: &str) -> Result<Uplink, UplinkError> {
    let value: Value = serde_json::from_str(text).map_err(|_| UplinkError::new("invalid_request", "the uplink frame must be a JSON object"))?;
    let Some(obj) = value.as_object() else {
        return Err(UplinkError::new("invalid_request", "the uplink frame must be a JSON object"));
    };
    let t = obj.get("t").and_then(Value::as_str).ok_or_else(|| UplinkError::new("invalid_request", "the uplink frame needs a t"))?;
    match t {
        "ping" => {
            if obj.keys().any(|k| k != "t") {
                return Err(UplinkError::new("invalid_request", "ping carries no other field"));
            }
            Ok(Uplink::Ping)
        }
        "subscribe" | "unsubscribe" => {
            for key in obj.keys() {
                if !matches!(key.as_str(), "t" | "id" | "topics" | "machine") {
                    return Err(UplinkError::new("invalid_request", format!("unknown field {key:?}: the account is bound by the session, never by a frame")));
                }
            }
            let id = match obj.get("id") {
                None | Some(Value::Null) => None,
                Some(Value::String(id)) if id.len() <= 64 => Some(id.clone()),
                Some(_) => return Err(UplinkError::new("invalid_request", "id must be a string of at most 64 characters")),
            };
            let Some(topics) = obj.get("topics").and_then(Value::as_array) else {
                return Err(UplinkError::new("invalid_request", "topics must be an array"));
            };
            if topics.is_empty() || topics.len() > MAX_TOPICS {
                return Err(UplinkError::new("too_many_topics", format!("name 1 to {MAX_TOPICS} topics")));
            }
            let machine = match obj.get("machine") {
                None | Some(Value::Null) => MachineFilter::All,
                Some(Value::String(m)) if m == "all" => MachineFilter::All,
                Some(Value::String(m)) if !m.trim().is_empty() && m.len() <= 256 => MachineFilter::Only(m.trim().to_ascii_lowercase()),
                Some(_) => return Err(UplinkError::new("invalid_request", "machine must be \"all\" or one machine id")),
            };
            let mut keys = Vec::new();
            for topic in topics {
                let Some(name) = topic.as_str() else {
                    return Err(UplinkError::new("invalid_request", "every topic must be a string"));
                };
                let Some(topic) = Topic::parse(name) else {
                    return Err(UplinkError::new("unknown_topic", format!("unknown topic {name:?}")));
                };
                let key = SubKey { topic, machine: machine.clone() };
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            if t == "subscribe" {
                Ok(Uplink::Subscribe { id, keys })
            } else {
                Ok(Uplink::Unsubscribe { id, keys })
            }
        }
        other => Err(UplinkError::new("unknown_topic", format!("unknown uplink {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue() -> (SendQueue, mpsc::Receiver<OutFrame>) {
        send_queue()
    }

    #[test]
    fn a_channel_reaches_only_its_own_account() {
        let bus = Bus::default();
        let mut mine = bus.receiver(7);
        let mut other = bus.receiver(8);
        bus.publish_text(7, json!({ "t": "machine.online", "machineId": "m", "at": 1 }));
        let got = mine.try_recv().expect("the own account receives");
        assert_eq!(got.as_ref(), &BusEvent::Text(json!({ "t": "machine.online", "machineId": "m", "at": 1 })));
        assert!(other.try_recv().is_err(), "the other account's channel carries nothing");
        // Publishing to an account without a receiver drops (nobody listens).
        bus.publish_text(9, json!({ "t": "machine.online" }));
        assert_eq!(bus.receiver_count(9), 0);
    }

    #[test]
    fn a_forged_or_unknown_uplink_field_is_refused() {
        // The account id can never ride in a frame: an unknown field is refused.
        let err = parse_uplink(r#"{"t":"subscribe","topics":["presence"],"accountId":9}"#).unwrap_err();
        assert_eq!(err.code, "invalid_request");
        assert!(parse_uplink(r#"{"t":"subscribe","topics":["presence"],"account_id":9}"#).is_err());
        assert!(parse_uplink(r#"{"t":"subscribe","topics":["admin"]}"#).is_err(), "an unknown topic is refused");
        assert!(parse_uplink(r#"{"t":"subscribe","topics":[]}"#).is_err());
        assert!(parse_uplink(r#"{"t":"subscribe","topics":["presence","traffic","activity","presence"]}"#).is_err(), "more than 3 topics");
        assert!(parse_uplink(r#"{"t":"wat"}"#).is_err());
        assert!(parse_uplink("not json").is_err());
        assert!(parse_uplink("[]").is_err());
        assert!(parse_uplink(r#"{"t":"ping","extra":1}"#).is_err());
        // The well-formed ops parse; the machine filter lowercases.
        let op = parse_uplink(r#"{"t":"subscribe","id":"s1","topics":["presence","traffic"],"machine":"Dsh-ABC"}"#).unwrap();
        assert_eq!(op, Uplink::Subscribe {
            id: Some("s1".to_owned()),
            keys: vec![
                SubKey { topic: Topic::Presence, machine: MachineFilter::Only("dsh-abc".to_owned()) },
                SubKey { topic: Topic::Traffic, machine: MachineFilter::Only("dsh-abc".to_owned()) },
            ],
        });
        assert_eq!(parse_uplink(r#"{"t":"ping"}"#).unwrap(), Uplink::Ping);
        assert_eq!(parse_uplink(r#"{"t":"unsubscribe","topics":["activity"]}"#).unwrap(), Uplink::Unsubscribe { id: None, keys: vec![SubKey { topic: Topic::Activity, machine: MachineFilter::All }] });
    }

    #[test]
    fn a_foreign_machine_filter_is_refused() {
        let scope: HashSet<String> = ["dsh-mine".to_owned()].into_iter().collect();
        assert!(authorize_machine(&MachineFilter::All, &scope).is_ok());
        assert!(authorize_machine(&MachineFilter::Only("dsh-mine".to_owned()), &scope).is_ok());
        assert!(authorize_machine(&MachineFilter::Only("DSH-MINE".to_owned()), &scope).is_ok(), "case-insensitive");
        assert_eq!(authorize_machine(&MachineFilter::Only("dsh-foreign".to_owned()), &scope), Err("machine_not_allowed"));
    }

    #[test]
    fn the_connection_caps_hold() {
        let bus = Bus::default();
        for i in 0..CONNS_PER_ACCOUNT {
            let (out, _rx) = queue();
            bus.register(7, [i as u8; 32], 10_000, out).unwrap_or_else(|e| panic!("conn {i}: {e}"));
        }
        let (out, _rx) = queue();
        assert_eq!(bus.register(7, [99; 32], 10_000, out), Err("bus_busy"), "the per-account cap");
        // Another account still fits, up to the global cap.
        let mut total = CONNS_PER_ACCOUNT;
        let mut account = 8;
        while total < CONNS_GLOBAL {
            let (out, _rx) = queue();
            bus.register(account, [account as u8; 32], 10_000, out).expect("below the global cap");
            total += 1;
            account += 1;
        }
        let (out, _rx) = queue();
        assert_eq!(bus.register(account, [account as u8; 32], 10_000, out), Err("bus_busy"), "the global cap");
        assert_eq!(bus.conn_count(), CONNS_GLOBAL);
    }

    #[tokio::test]
    async fn a_lagging_receiver_is_told_to_resync_not_blocked() {
        let bus = Bus::default();
        let mut rx = bus.receiver(7);
        for i in 0..(BROADCAST_CAP + 10) {
            bus.publish_text(7, json!({ "t": "machine.online", "machineId": format!("m{i}"), "at": i }));
        }
        // The first recv reports the lag (the oldest frames were overwritten).
        let lagged = rx.recv().await;
        assert!(matches!(lagged, Err(broadcast::error::RecvError::Lagged(_))), "the slow receiver lags: {lagged:?}");
        // The producer never blocked: the newest event is still there.
        let mut last = None;
        while let Ok(event) = rx.try_recv() {
            last = Some(event);
        }
        assert!(last.is_some(), "the channel kept the newest events");
        // The resync signal is debounced to one per second.
        let (out, _rx) = queue();
        let conn = bus.register(7, [1; 32], 10_000, out).unwrap();
        bus.subscribe(conn, SubKey { topic: Topic::Presence, machine: MachineFilter::All }, SubState::default());
        bus.mark_resync(conn, &[Topic::Presence]);
        let signal = bus.take_resync(conn, 5_000).expect("the resync signal");
        assert_eq!(signal, json!({ "t": "resync", "topics": ["presence"] }));
        bus.mark_resync(conn, &[Topic::Presence]);
        assert!(bus.take_resync(conn, 5_500).is_none(), "debounced within the second");
        assert!(bus.take_resync(conn, 6_000).is_some(), "due again after the second");
    }

    #[test]
    fn a_disconnect_releases_the_receiver_and_the_registration() {
        let bus = Bus::default();
        let rx = bus.receiver(7);
        assert_eq!(bus.receiver_count(7), 1);
        let (out, out_rx) = queue();
        let conn = bus.register(7, [1; 32], 10_000, out).unwrap();
        assert_eq!(bus.conn_count(), 1);
        drop(rx);
        drop(out_rx);
        bus.unregister(conn);
        assert_eq!(bus.receiver_count(7), 0, "the receiver is released on disconnect");
        assert_eq!(bus.conn_count(), 0);
    }

    #[test]
    fn subscriptions_replace_by_key_and_filter_delivery() {
        let bus = Bus::default();
        let (out, mut out_rx) = queue();
        let conn = bus.register(7, [1; 32], 10_000, out).unwrap();
        let all = SubKey { topic: Topic::Presence, machine: MachineFilter::All };
        let one = SubKey { topic: Topic::Presence, machine: MachineFilter::Only("m1".to_owned()) };
        bus.subscribe(conn, all.clone(), SubState::default());
        bus.subscribe(conn, one.clone(), SubState::default()); // a second key, not a replacement of All
        assert_eq!(bus.subscriptions(conn).len(), 2);
        bus.subscribe(conn, one.clone(), SubState { snapshot_at_ms: 500, keys: ["m1".to_owned()].into_iter().collect(), traffic_ts_ms: 0 });
        assert_eq!(bus.subscriptions(conn).len(), 2, "the same key replaces");
        // An m1 event at or before the snapshot with the snapshot's key is a duplicate.
        let frames = bus.deliver(conn, &BusEvent::Text(json!({ "t": "machine.online", "machineId": "m1", "at": 400 })));
        assert_eq!(frames.len(), 1, "only the All subscription delivers it (the Only one dedupes)");
        // A newer m1 event passes both keys, with per-topic sequence numbers.
        let frames = bus.deliver(conn, &BusEvent::Text(json!({ "t": "machine.offine", "machineId": "m1", "at": 600 })));
        assert!(frames.is_empty(), "an unknown t delivers nothing");
        let frames = bus.deliver(conn, &BusEvent::Text(json!({ "t": "machine.offline", "machineId": "m1", "at": 600 })));
        assert_eq!(frames.len(), 2);
        let mut seqs: Vec<u64> = frames.iter().map(|f| match f { OutFrame::Text(t) => serde_json::from_str::<Value>(t).unwrap()["seq"].as_u64().unwrap(), _ => panic!("text") }).collect();
        seqs.sort_unstable();
        assert_eq!(seqs, vec![2, 3], "the per-topic sequence grows across deliveries");
        // m2 reaches only the All subscription; activity reaches none (not subscribed).
        assert_eq!(bus.deliver(conn, &BusEvent::Text(json!({ "t": "machine.online", "machineId": "m2", "at": 700 }))).len(), 1);
        assert!(bus.deliver(conn, &BusEvent::Text(json!({ "t": "activity.record", "id": 1, "atMs": 700 }))).is_empty());
        // Unsubscribe the Only key: m1 now reaches one subscription.
        let gone = bus.unsubscribe(conn, &[one]);
        assert!(gone.is_empty(), "the All presence subscription remains");
        assert_eq!(bus.deliver(conn, &BusEvent::Text(json!({ "t": "machine.online", "machineId": "m1", "at": 800 }))).len(), 1);
        let gone = bus.unsubscribe(conn, &[all]);
        assert_eq!(gone, vec![Topic::Presence], "the topic lost its last subscription");
        assert!(out_rx.try_recv().is_err(), "delivery builds frames; the caller queues them");
    }

    #[test]
    fn traffic_samples_filter_and_dedupe_by_ts() {
        let bus = Bus::default();
        let (out, _rx) = queue();
        let conn = bus.register(7, [1; 32], 10_000, out).unwrap();
        bus.assign_slots(conn, &["m1".to_owned(), "m2".to_owned()]);
        bus.subscribe(conn, SubKey { topic: Topic::Traffic, machine: MachineFilter::All }, SubState { traffic_ts_ms: 1_000, ..Default::default() });
        let aggregate = TrafficSample { machine_id: None, ts_ms: 2_000, rates: [10, 20, 30, 40] };
        let frames = bus.deliver(conn, &BusEvent::Sample(aggregate.clone()));
        assert_eq!(frames.len(), 1);
        match &frames[0] {
            OutFrame::Binary(data) => {
                assert_eq!(data.len(), SAMPLE_BYTES);
                assert_eq!(data[0], 0, "the aggregate kind");
                assert_eq!(data[1], 0, "the aggregate slot");
                assert_eq!(u64::from_le_bytes(data[2..10].try_into().unwrap()), 2_000);
                assert_eq!(u32::from_le_bytes(data[10..14].try_into().unwrap()), 10);
                assert_eq!(u32::from_le_bytes(data[22..26].try_into().unwrap()), 40);
            }
            _ => panic!("a binary sample"),
        }
        // A per-machine sample carries its assigned slot; an old ts is a duplicate.
        let m1 = TrafficSample { machine_id: Some("m1".to_owned()), ts_ms: 2_000, rates: [1, 2, 3, 4] };
        let frames = bus.deliver(conn, &BusEvent::Sample(m1.clone()));
        assert_eq!(frames.len(), 1);
        match &frames[0] { OutFrame::Binary(data) => { assert_eq!((data[0], data[1]), (1, 1)); } _ => panic!("binary") }
        assert!(bus.deliver(conn, &BusEvent::Sample(TrafficSample { ts_ms: 999, ..m1.clone() })).is_empty(), "the snapshot ts dedupes");
        // A machine filter receives only its machine.
        let (out2, _rx2) = queue();
        let conn2 = bus.register(7, [2; 32], 10_000, out2).unwrap();
        bus.assign_slots(conn2, &["m1".to_owned()]);
        bus.subscribe(conn2, SubKey { topic: Topic::Traffic, machine: MachineFilter::Only("m1".to_owned()) }, SubState::default());
        assert!(bus.deliver(conn2, &BusEvent::Sample(aggregate)).is_empty(), "the aggregate is not the machine");
        assert_eq!(bus.deliver(conn2, &BusEvent::Sample(m1)).len(), 1);
        assert!(bus.deliver(conn2, &BusEvent::Sample(TrafficSample { machine_id: Some("m2".to_owned()), ts_ms: 3_000, rates: [0; 4] })).is_empty());
    }

    #[test]
    fn the_binary_sample_is_26_little_endian_bytes() {
        let sample = TrafficSample { machine_id: Some("m".to_owned()), ts_ms: 0x0102_0304_0506_0708, rates: [0x1112_1314, 0x2122_2324, 0x3132_3334, 0x4142_4344] };
        let bytes = encode_sample(1, 7, &sample);
        assert_eq!(bytes.len(), 26);
        assert_eq!(&bytes[0..2], &[1, 7]);
        assert_eq!(&bytes[2..10], &[0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01]);
        assert_eq!(&bytes[10..14], &[0x14, 0x13, 0x12, 0x11]);
        assert_eq!(&bytes[14..18], &[0x24, 0x23, 0x22, 0x21]);
        assert_eq!(&bytes[18..22], &[0x34, 0x33, 0x32, 0x31]);
        assert_eq!(&bytes[22..26], &[0x44, 0x43, 0x42, 0x41]);
    }

    #[test]
    fn kick_session_closes_the_connections_of_the_hash() {
        let bus = Bus::default();
        let (out, mut out_rx) = queue();
        let conn = bus.register(7, [0xaa; 32], 10_000, out).unwrap();
        let (out2, mut out_rx2) = queue();
        bus.register(7, [0xbb; 32], 10_000, out2).unwrap();
        assert_eq!(bus.kick_session(&[0xaa; 32], CLOSE_SESSION_ENDED), 1);
        match out_rx.try_recv().expect("the close frame") {
            OutFrame::Close { code, reason } => {
                assert_eq!(code, axum::extract::ws::close_code::POLICY);
                assert_eq!(reason, CLOSE_SESSION_ENDED);
            }
            _ => panic!("a close frame"),
        }
        assert!(out_rx2.try_recv().is_err(), "the other session stays open");
        bus.unregister(conn);
    }

    #[test]
    fn a_grant_revoke_drops_only_that_machines_presence_subscriptions() {
        let bus = Bus::default();
        let (out, _rx) = queue();
        let conn = bus.register(7, [1; 32], 10_000, out).unwrap();
        bus.subscribe(conn, SubKey { topic: Topic::Presence, machine: MachineFilter::Only("m1".to_owned()) }, SubState::default());
        bus.subscribe(conn, SubKey { topic: Topic::Presence, machine: MachineFilter::Only("m2".to_owned()) }, SubState::default());
        bus.subscribe(conn, SubKey { topic: Topic::Traffic, machine: MachineFilter::Only("m1".to_owned()) }, SubState::default());
        bus.subscribe(conn, SubKey { topic: Topic::Presence, machine: MachineFilter::All }, SubState::default());
        assert_eq!(bus.revoke_machine(7, "M1"), 1, "only the m1 presence subscription");
        let keys = bus.subscriptions(conn);
        assert_eq!(keys.len(), 3);
        assert!(keys.iter().any(|k| k.topic == Topic::Traffic && k.machine == MachineFilter::Only("m1".to_owned())), "the own traffic continues regardless of grant state");
        assert!(keys.iter().any(|k| k.topic == Topic::Presence && k.machine == MachineFilter::Only("m2".to_owned())));
        assert_eq!(bus.revoke_machine(8, "m2"), 0, "another account's subscriptions are untouched");
    }

    #[test]
    fn the_send_queue_holds_its_byte_budget() {
        let (out, mut rx) = queue();
        assert!(out.try_send(OutFrame::Text("x".repeat(SEND_QUEUE_BYTES))));
        assert!(!out.try_send(OutFrame::Text("y".to_owned())), "the budget is full");
        out.written(SEND_QUEUE_BYTES);
        assert!(out.try_send(OutFrame::Text("y".to_owned())));
        assert!(matches!(rx.try_recv(), Ok(OutFrame::Text(_))));
    }
}
