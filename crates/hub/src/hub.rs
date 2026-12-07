//! The Hub's connection table: the hello credential rules, admission and the one live
//! connection per device.
//!
//! All connection tasks share one `Arc<Hub>`. Every method holds the table lock only
//! for a few synchronous `try_send` calls (never across an `.await`). The table writes
//! to a connection only to close it (a replacement, the shutdown): a connection
//! learns of no other connection, and the page traffic rides on [`Tunnels`], the page
//! tunnel registry the Hub carries.

use std::collections::BTreeMap;
#[cfg(test)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{close_code, close_code::AWAY, CloseFrame, Message};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{mpsc, Notify};

use crate::auth::Credential;
use crate::proto::{self, ConnId, HELLO_AUTH_MAX_SKEW_MS, HubError, Role};
use crate::store::{DeviceKeyRow, DeviceRow, Store, Write};
use crate::tunnel::Tunnels;
use crate::log_info;

/// 1008 close reason when a later authenticated hello presents another key for a device.
pub const CLOSE_KEY_CHANGED: &str = "device key changed";
/// 1008 close reason of the connection an authenticated hello of its device replaces.
pub const CLOSE_REPLACED: &str = "replaced by a new connection";
/// 1008 close reason of a hello whose `auth.nonce` was already accepted for the device.
pub const CLOSE_REPLAY: &str = "hello auth replay";
/// 1008 close reason of a hello without a credential for a device whose key is pinned.
pub const CLOSE_KEY_REQUIRED: &str = "device key required";
/// 1008 close reason of a hello that proves no admitted principal (closed mode).
pub const CLOSE_ADMISSION: &str = "admission refused";
/// The close reason of the page streams of an account session that ended (logout, a disabled
/// or deleted account, a revoked session, a password an administrator overwrote).
pub const CLOSE_SESSION_ENDED: &str = "session ended";
/// The close reason of a hello or a join the Hub could not decide because its account store did
/// not answer (R4 of the 2026-12-04 flow review). Unlike every other reason it closes 1013 (try
/// again later), with no error frame before it: the gate reconnects with backoff, a join with
/// the same ticket, which the failed attempt did not spend.
pub const CLOSE_STORE_UNAVAILABLE: &str = "store_unavailable";
/// Most nonces the Hub remembers; past it the entry closest to expiry is dropped (the window
/// is five minutes, so this bounds memory under a flood of genuine hellos, never a flood of
/// forgeries: only verified credentials are remembered).
const REPLAY_CAP: usize = 4096;

/// Peer counts reported by `GET /healthz`. `host` and `ctrl` are inclusive: a `both`
/// peer is counted in both, and additionally in `both`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PeerCounts {
    pub host: usize,
    pub ctrl: usize,
    pub both: usize,
}

/// Outbound frames a connection may have queued: at most `OUTBOUND_QUEUE` frames and
/// `OUTBOUND_QUEUE_BYTES` bytes, whichever limit comes first. The byte budget keeps a
/// burst of large frames (a 512 KiB file chunk is about 700 KB of base64) from pinning
/// memory behind a slow socket.
pub const OUTBOUND_QUEUE: usize = 256;
pub const OUTBOUND_QUEUE_BYTES: usize = 16 * 1024 * 1024;


/// A connection's outbound queue, shared with the Hub. Clones share the byte counter.
#[derive(Clone, Debug)]
pub struct Outbound {
    tx: mpsc::Sender<Message>,
    queued_bytes: Arc<AtomicUsize>,
}

impl Outbound {
    pub fn channel(capacity: usize) -> (Outbound, mpsc::Receiver<Message>) {
        let (tx, rx) = mpsc::channel(capacity);
        (Outbound { tx, queued_bytes: Arc::new(AtomicUsize::new(0)) }, rx)
    }

    /// Queue one Hub-built frame as JSON text.
    pub fn try_send_frame(&self, text: &str) -> bool {
        self.try_send(Message::Text(text.to_owned().into()))
    }

    /// Non-blocking; `false` when the queue is full, over its byte budget or closed.
    pub fn try_send(&self, msg: Message) -> bool {
        let bytes = message_bytes(&msg);
        let reserved = self.queued_bytes.fetch_update(Ordering::AcqRel, Ordering::Acquire, |q| {
            (q + bytes <= OUTBOUND_QUEUE_BYTES).then_some(q + bytes)
        });
        if reserved.is_err() {
            return false;
        }
        if self.tx.try_send(msg).is_err() {
            self.queued_bytes.fetch_sub(bytes, Ordering::AcqRel);
            return false;
        }
        true
    }

    /// Account for a frame the connection task has written to the socket.
    pub fn written(&self, bytes: usize) {
        self.queued_bytes.fetch_sub(bytes, Ordering::AcqRel);
    }
}

/// Wire size of a frame, for the outbound byte budget.
pub(crate) fn message_bytes(msg: &Message) -> usize {
    match msg {
        Message::Text(text) => text.len(),
        Message::Binary(data) => data.len(),
        _ => 32,
    }
}

/// A joined connection. `out` feeds the connection task's outbound queue.
#[derive(Clone)]
pub struct Peer {
    pub conn_id: ConnId,
    pub role: Role,
    pub device_id: String,
    pub name: String,
    pub out: Outbound,
    /// The hello carried a credential whose signature verified under the key pinned
    /// for `device_id`. `false`: the device id is self-declared.
    pub auth: bool,
    /// What admitted the connection (`None` in open mode, without a proof).
    pub principal: Option<Principal>,
}

/// Everything `Hub::join` needs to register an accepted hello.
pub struct JoinRequest {
    pub conn_id: ConnId,
    pub role: Role,
    pub device_id: String,
    pub name: String,
    pub out: Outbound,
    /// The verified credential of `hello.auth`, when the hello carried one (`crate::auth::verify`).
    pub credential: Option<Credential>,
    /// The principal admission proved (`crate::conn`), carried onto the peer.
    pub principal: Option<Principal>,
}

/// A refused hello: the `error` frame for the peer and, when set, the 1008 close
/// reason that ends the connection right after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRefused {
    pub error: HubError,
    pub close: Option<&'static str>,
}

impl JoinRefused {
    pub fn closing(error: HubError, close: &'static str) -> Self {
        JoinRefused { error, close: Some(close) }
    }
}

/// The key pinned for a device (trust on first use: the first authenticated hello of a
/// `deviceId` pins its key; a later hello under another key is refused). The hello's `room` only
/// enters the signed statement, so a device id pins one key whatever value it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceKey {
    pub key: [u8; 32],
    pub key_id: String,
}

impl From<DeviceKeyRow> for DeviceKey {
    fn from(row: DeviceKeyRow) -> Self {
        DeviceKey { key: row.public_key.as_slice().try_into().expect("device_keys.public_key is 32 bytes"), key_id: row.key_id }
    }
}

/// Whether a hello must prove a principal before it joins. The library's
/// default is `Open` (today's behaviour, which the in-memory unit tests rely on); the binary
/// applies the setting `HUB_ADMISSION`, whose default is `Closed`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Admission {
    /// Every hello joins; only the credential rules apply.
    #[default]
    Open,
    /// A hello must prove an allowlisted device key.
    Closed,
}

impl Admission {
    /// The spelling of the setting; anything else is an error naming the two values.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "open" => Ok(Admission::Open),
            "closed" => Ok(Admission::Closed),
            _ => Err(format!("unknown admission mode {text:?}: use open or closed")),
        }
    }

    /// The spelling the start-up log names.
    pub fn as_str(self) -> &'static str {
        match self {
            Admission::Open => "open",
            Admission::Closed => "closed",
        }
    }
}

/// What admitted a connection. A connection on `/tunnel` is a machine's gate, so
/// the one principal is its allowlisted key; a hello that names an account session is refused
/// (the account sessions of a plugin or a command line left on 2026-12-05,
/// `docs/implement/hub-admin-2026-12-05.md`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Principal {
    /// A key on the device allowlist (`device_allowlist`); no account.
    Device,
}
struct Table {
    next_conn_id: ConnId,
    peers: BTreeMap<ConnId, Peer>,
    /// Persistence is on (`DRC_PG_URL`): sync methods record writes here and the
    /// connection tasks hand them to the writer (`Hub::flush_writes`).
    persist: bool,
    writes: Vec<Write>,
    /// `deviceId` -> the pinned key, loaded from `device_keys` at start-up and grown by the
    /// first authenticated hello of a device.
    keys: BTreeMap<String, DeviceKey>,
    /// `(deviceId, nonce)` -> the ms until which the signed statement is valid; a hello
    /// repeating a remembered nonce inside that window is a replay and is refused.
    replays: BTreeMap<(String, [u8; 32]), u64>,
}

/// Wall clock in ms since the epoch; tests inject a fixed one.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

fn system_now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The system clock as a [`Clock`]: `main` shares one between the Hub and the account store.
pub fn system_clock() -> Clock {
    Arc::new(system_now_ms)
}
pub struct Hub {
    table: Mutex<Table>,
    /// Number of connection tasks currently running; used to drain on shutdown.
    live: AtomicUsize,
    idle: Notify,
    clock: Clock,
    store: Store,
    /// 0 = open, 1 = closed ([`Admission`]); set once by `set_admission`.
    admission: AtomicU8,
    /// page-tunnel/0: the machine registry and every live relayed stream.
    tunnels: Tunnels,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

/// Keeps `Hub::live` accurate for the lifetime of a connection task.
pub struct LiveGuard {
    hub: Arc<Hub>,
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        if self.hub.live.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.hub.idle.notify_waiters();
        }
    }
}

impl Hub {
    pub fn new() -> Self {
        Hub::with_clock(Arc::new(system_now_ms))
    }

    pub fn with_clock(clock: Clock) -> Self {
        Hub::with_clock_and_store(clock, Store::disabled())
    }

    /// A Hub on the system clock whose sync methods also record PostgreSQL writes
    /// (`Hub::flush_writes`).
    pub fn with_store(store: Store) -> Self {
        Hub::with_store_and_keys(store, Vec::new())
    }

    /// The same, seeded with the device keys the store pins (`main` loads them before
    /// the Hub serves, so a restart never widens a device's accepted key).
    pub fn with_store_and_keys(store: Store, keys: Vec<DeviceKeyRow>) -> Self {
        Hub::with_clock_store_and_keys(Arc::new(system_now_ms), store, keys)
    }

    /// A Hub on `clock` whose sync methods also record PostgreSQL writes.
    pub fn with_clock_and_store(clock: Clock, store: Store) -> Self {
        Hub::with_clock_store_and_keys(clock, store, Vec::new())
    }

    /// The same, seeded with the device keys the store already pins (`Store::device_keys`
    /// at start-up), so a restarted Hub still refuses a changed key.
    pub fn with_clock_store_and_keys(clock: Clock, store: Store, keys: Vec<DeviceKeyRow>) -> Self {
        let persist = store.enabled();
        Hub {
            table: Mutex::new(Table {
                next_conn_id: 1,
                peers: BTreeMap::new(),
                keys: keys.into_iter().map(|row| (row.device_id.clone(), DeviceKey::from(row))).collect(),
                replays: BTreeMap::new(),
                persist,
                writes: Vec::new(),
            }),
            live: AtomicUsize::new(0),
            idle: Notify::new(),
            clock,
            store,
            admission: AtomicU8::new(0),
            tunnels: Tunnels::new(),
        }
    }

    /// page-tunnel/0: the machine registry and the live streams of every tunnel.
    pub fn tunnels(&self) -> &Tunnels {
        &self.tunnels
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The admission mode of this Hub (open until `set_admission`).
    pub fn admission(&self) -> Admission {
        if self.admission.load(Ordering::Acquire) == 1 {
            Admission::Closed
        } else {
            Admission::Open
        }
    }

    /// Set the admission mode; `main` does this once before serving.
    pub fn set_admission(&self, mode: Admission) {
        self.admission.store(u8::from(mode == Admission::Closed), Ordering::Release);
    }

    /// End what a browser holds under the account session whose token hash is `session_hash`
    /// (a logout, a disabled or deleted account, a revoked session): its page streams close
    /// with `revoked` and `reason`, and its machine cookies name nothing from now on. Returns
    /// how many streams were closed.
    pub fn kick_session(&self, session_hash: &[u8; 32], reason: &'static str) -> usize {
        // The browser event bus connections of the session close with it (the event-bus design).
        self.tunnels.bus().kick_session(session_hash, reason);
        self.tunnels.close_streams_of_session(session_hash, page_tunnel::CloseReason::new(page_tunnel::CloseCode::Revoked, reason))
    }

    /// Hand everything the sync methods recorded since the last call to the writer.
    pub fn flush_writes(&self) {
        let writes = std::mem::take(&mut self.lock().writes);
        for write in writes {
            self.store.enqueue(write);
        }
    }

    /// The device id of a joined connection.
    pub fn device_of(&self, conn_id: ConnId) -> Option<String> {
        let table = self.lock();
        table.peers.get(&conn_id).map(|p| p.device_id.clone())
    }

    pub fn now_ms(&self) -> u64 {
        (self.clock)()
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a device presented a verified key: from then on a plain hello under its id is
    /// a look-alike and is refused.
    pub fn is_pinned(&self, device_id: &str) -> bool {
        self.lock().keys.contains_key(device_id)
    }

    /// Reserve the identifier a connection carries in `welcome.connId`.
    pub fn alloc_conn_id(&self) -> ConnId {
        let mut table = self.lock();
        let id = table.next_conn_id;
        table.next_conn_id += 1;
        id
    }

    /// Register a running connection task; the counter drops when the guard is dropped.
    pub fn track(self: &Arc<Self>) -> LiveGuard {
        self.live.fetch_add(1, Ordering::AcqRel);
        LiveGuard { hub: self.clone() }
    }

    /// Register an accepted hello. Returns the `welcome` frame for the new connection.
    ///
    /// With a credential the hello is the device's authenticated one. Under the table
    /// lock, in this order: a key other than the one pinned for `deviceId` is refused
    /// (`unauthorized`, 1008 `device key changed`); a first credential pins its key (written
    /// to `device_keys`); a nonce the device already used inside the validity window is
    /// refused (1008 `hello auth replay`); then every earlier connection of that device,
    /// authenticated or not, is removed and closed with 1008 `replaced by a new
    /// connection`. A hello without a credential for a device whose key is pinned is refused
    /// (`unauthorized`, 1008 `device key required`): once a device presented a key, a plain hello
    /// under its id is a look-alike, whatever it would send or read. Any other hello without a
    /// credential is registered as before, under its self-declared device id.
    pub fn join(&self, req: JoinRequest) -> Result<Value, JoinRefused> {
        let conn_id = req.conn_id;
        let now = self.now_ms();
        let mut table = self.lock();
        let mut replaced: Vec<(ConnId, Outbound)> = Vec::new();
        let auth = req.credential.is_some();
        if req.credential.is_none() && table.keys.contains_key(&req.device_id) {
            return Err(JoinRefused::closing(
                HubError::unauthorized(format!("device {} presented a key before and this hello carried none ({CLOSE_KEY_REQUIRED})", req.device_id)),
                CLOSE_KEY_REQUIRED,
            ));
        }
        if let Some(credential) = &req.credential {
            match table.keys.get(&req.device_id) {
                Some(pinned) if pinned.key != credential.key => {
                    // The connection task logs the refusal with its close reason.
                    return Err(JoinRefused::closing(
                        HubError::unauthorized(format!(
                            "the key pinned for device {} differs from hello.auth.pub; the Hub keeps the first pinned key ({CLOSE_KEY_CHANGED})",
                            req.device_id
                        )),
                        CLOSE_KEY_CHANGED,
                    ));
                }
                Some(_) => {}
                None => {
                    table.keys.insert(req.device_id.clone(), DeviceKey { key: credential.key, key_id: credential.key_id.clone() });
                    table.note(Write::DeviceKey(DeviceKeyRow { device_id: req.device_id.clone(), public_key: credential.key.to_vec(), key_id: credential.key_id.clone() }));
                    log_info!("device key pinned device={} key_id={}", req.device_id, credential.key_id);
                }
            }
            // The nonce is single use while the statement it signed is valid.
            let replay = (req.device_id.clone(), credential.nonce);
            table.replays.retain(|_, until| *until > now);
            if table.replays.contains_key(&replay) {
                return Err(JoinRefused::closing(
                    HubError::unauthorized(format!("hello.auth.nonce was already accepted for device {} inside its validity window ({CLOSE_REPLAY})", req.device_id)),
                    CLOSE_REPLAY,
                ));
            }
            if table.replays.len() >= REPLAY_CAP && let Some(oldest) = table.replays.iter().min_by_key(|(_, until)| **until).map(|(key, _)| key.clone()) {
                table.replays.remove(&oldest);
            }
            table.replays.insert(replay, credential.ts.saturating_add(HELLO_AUTH_MAX_SKEW_MS));
            // One live connection per device: the authenticated hello takes over.
            let old: Vec<ConnId> = table.peers.values().filter(|p| p.device_id == req.device_id).map(|p| p.conn_id).collect();
            for id in old {
                if let Some(peer) = table.peers.remove(&id) {
                    table.note(Write::DeviceSeen(peer.device_id.clone()));
                    log_info!("replaced conn={id} device={} by conn={conn_id} reason={CLOSE_REPLACED}", peer.device_id);
                    replaced.push((id, peer.out));
                }
            }
        }
        let me = Peer {
            conn_id,
            role: req.role,
            device_id: req.device_id,
            name: req.name,
            out: req.out,
            auth,
            principal: req.principal,
        };
        table.note(Write::Device(DeviceRow { device_id: me.device_id.clone(), name: me.name.clone(), role: me.role.as_str().to_owned() }));
        table.peers.insert(conn_id, me);
        drop(table);

        for (_, out) in replaced {
            // A full queue still ends the old connection: this is its last sender, so when it
            // is dropped here the connection task sees the queue close ("dropped by hub").
            out.try_send(close_frame(close_code::POLICY, CLOSE_REPLACED));
        }
        Ok(proto::welcome_frame(conn_id))
    }

    /// Remove a connection (a disconnect, or one that never said hello). Returns whether it
    /// was registered.
    pub fn leave(&self, conn_id: ConnId) -> bool {
        let mut table = self.lock();
        let Some(peer) = table.peers.remove(&conn_id) else {
            return false;
        };
        table.note(Write::DeviceSeen(peer.device_id.clone()));
        true
    }

    pub fn peer_counts(&self) -> PeerCounts {
        let table = self.lock();
        let mut counts = PeerCounts::default();
        for peer in table.peers.values() {
            counts.host += peer.role.is_host() as usize;
            counts.ctrl += peer.role.is_ctrl() as usize;
            counts.both += (peer.role == Role::Both) as usize;
        }
        counts
    }

    /// Graceful shutdown: queue a Close frame for every joined peer and drop all
    /// outbound queues so the connection tasks finish. Returns the peer count.
    pub fn shutdown(&self) -> usize {
        let peers: Vec<Peer> = {
            let mut table = self.lock();
            std::mem::take(&mut table.peers).into_values().collect()
        };
        for peer in &peers {
            let _ = peer.out.try_send(close_frame(AWAY, "hub shutdown"));
        }
        peers.len()
    }

    /// Wait until no connection task is running, or `timeout` elapses.
    pub async fn wait_idle(&self, timeout: Duration) -> bool {
        let idle = async {
            loop {
                let notified = self.idle.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.live.load(Ordering::Acquire) == 0 {
                    break;
                }
                notified.await;
            }
        };
        tokio::time::timeout(timeout, idle).await.is_ok()
    }
}

impl Table {
    /// Record a write for the writer task (only when persistence is on).
    fn note(&mut self, write: Write) {
        if self.persist {
            self.writes.push(write);
        }
    }
}

/// A WebSocket Close frame with a code (`axum::extract::ws::close_code`) and a reason.
pub(crate) fn close_frame(code: u16, reason: &str) -> Message {
    Message::Close(Some(CloseFrame { code, reason: reason.into() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::ErrorCode;
    use serde_json::json;
    use tokio::sync::mpsc::Receiver;

    /// Register a peer with a bounded outbound queue. Returns its conn id, the
    /// receiver for frames the Hub sends it (never its own welcome) and the welcome
    /// frame `Hub::join` returned.
    fn joined(hub: &Hub, role: Role, device: &str) -> (ConnId, Receiver<Message>, Value) {
        let conn_id = hub.alloc_conn_id();
        let (out, rx) = Outbound::channel(16);
        let welcome = hub.join(JoinRequest { conn_id, role, device_id: device.into(), name: format!("{device}-name"), out, credential: None, principal: None }).expect("a plain hello joins");
        assert_eq!(welcome["t"], "welcome");
        (conn_id, rx, welcome)
    }

    // ---- the hello credential -------------------------------------------------------

    /// A verified credential as `crate::auth::verify` returns it: the signature was verified
    /// there, the table only consumes the key, the nonce and the statement's ts.
    fn credential(key: u8, nonce: u8, ts: u64) -> Credential {
        Credential { key_id: format!("key-{key}"), key: [key; 32], nonce: [nonce; 32], ts, session: None }
    }

    /// Join with a credential; the conn id, the receiver and the welcome, or the refusal.
    fn authenticated(hub: &Hub, role: Role, device: &str, credential: Credential) -> Result<(ConnId, Receiver<Message>, Value), JoinRefused> {
        let conn_id = hub.alloc_conn_id();
        let (out, rx) = Outbound::channel(16);
        hub.join(JoinRequest { conn_id, role, device_id: device.into(), name: format!("{device}-name"), out, credential: Some(credential), principal: None }).map(|welcome| (conn_id, rx, welcome))
    }

    /// The one queued frame, which must be the Hub's Close: its code and reason.
    fn close_reason(rx: &mut Receiver<Message>) -> (u16, String) {
        let msg = rx.try_recv().expect("a Close frame is queued");
        let Message::Close(Some(frame)) = msg else { panic!("expected a Close frame, got {msg:?}") };
        assert!(rx.try_recv().is_err(), "nothing follows the Close");
        (frame.code, frame.reason.to_string())
    }

    fn pinned(hub: &Hub, device: &str) -> Option<DeviceKey> {
        hub.lock().keys.get(device).cloned()
    }

    #[test]
    fn an_authenticated_hello_pins_its_key_and_replaces_the_devices_plain_connection() {
        let hub = Hub::new();
        let (plain, mut plain_rx, _) = joined(&hub, Role::Host, "dev-a");
        assert!(pinned(&hub, "dev-a").is_none());

        let (auth_id, mut auth_rx, welcome) = authenticated(&hub, Role::Host, "dev-a", credential(7, 1, 1_700_000_000_000)).expect("the first credential pins its key");
        assert_ne!(auth_id, plain);
        assert_eq!(welcome, json!({"t":"welcome","connId":auth_id}), "the welcome names the connection and nothing else");
        assert!(hub.is_pinned("dev-a"));
        assert_eq!(pinned(&hub, "dev-a"), Some(DeviceKey { key: [7; 32], key_id: "key-7".into() }));
        assert_eq!(hub.peer_counts(), PeerCounts { host: 1, ctrl: 0, both: 0 }, "one live connection per device");
        // The plain connection of the same device is the one the authenticated hello replaced.
        assert_eq!(close_reason(&mut plain_rx), (1008, CLOSE_REPLACED.to_owned()));
        assert!(auth_rx.try_recv().is_err(), "a replacement tells the connection that stays nothing");

        // The same key again (a new connection, a new nonce) is welcome and replaces in turn.
        let (_, mut second_rx, _) = authenticated(&hub, Role::Host, "dev-a", credential(7, 2, 1_700_000_000_000)).expect("the pinned key is accepted");
        assert_eq!(close_reason(&mut auth_rx), (1008, CLOSE_REPLACED.to_owned()));
        assert!(second_rx.try_recv().is_err());
        assert_eq!(pinned(&hub, "dev-a"), Some(DeviceKey { key: [7; 32], key_id: "key-7".into() }), "a pin is never rewritten");
        // The pin is per device id: another key under the id is refused, whatever `room` its hello
        // named.
        assert!(authenticated(&hub, Role::Host, "dev-a", credential(9, 1, 1_700_000_000_000)).is_err(), "one key per device id");
        assert_eq!(pinned(&hub, "dev-a"), Some(DeviceKey { key: [7; 32], key_id: "key-7".into() }));
    }

    #[test]
    fn a_changed_key_is_refused_with_1008_and_registers_nothing() {
        let hub = Hub::new();
        let (first, mut first_rx, _) = authenticated(&hub, Role::Host, "dev-a", credential(7, 1, 1_700_000_000_000)).expect("the first credential pins its key");
        let before = hub.peer_counts();
        let refused = authenticated(&hub, Role::Host, "dev-a", credential(8, 2, 1_700_000_000_000)).expect_err("another key is refused");
        assert_eq!(refused.error.code, ErrorCode::Unauthorized);
        assert!(refused.error.message.contains(CLOSE_KEY_CHANGED), "{}", refused.error.message);
        assert_eq!(refused.close, Some(CLOSE_KEY_CHANGED));
        assert_eq!(hub.peer_counts(), before, "the refused connection was not registered");
        assert_eq!(pinned(&hub, "dev-a"), Some(DeviceKey { key: [7; 32], key_id: "key-7".into() }), "the pin did not move");
        assert!(first_rx.try_recv().is_err(), "the pinned connection is left alone");
        assert_eq!(hub.peer_counts(), before);
        // The key id is a label, not the identity: the same key under another label is the same device.
        let same_key_other_label = Credential { key_id: "renamed".into(), ..credential(7, 3, 1_700_000_000_000) };
        let (_, mut renamed_rx, _) = authenticated(&hub, Role::Host, "dev-a", same_key_other_label).expect("the key, not the label, is the identity");
        assert_eq!(close_reason(&mut first_rx), (1008, CLOSE_REPLACED.to_owned()));
        assert!(renamed_rx.try_recv().is_err());
        assert_eq!(pinned(&hub, "dev-a"), Some(DeviceKey { key: [7; 32], key_id: "key-7".into() }), "the pin keeps its first label");
        let _ = first;
    }

    #[test]
    fn a_replayed_nonce_is_refused_inside_its_window_and_forgotten_after() {
        let (hub, now) = fixed_hub(1_700_000_000_000);
        let ts = 1_700_000_000_000;
        let (_, mut first_rx, _) = authenticated(&hub, Role::Ctrl, "dev-c", credential(3, 1, ts)).expect("first use");
        // A replay: another connection, the same (device, nonce) while the statement is valid.
        let refused = authenticated(&hub, Role::Ctrl, "dev-c", credential(3, 1, ts)).expect_err("the nonce is single use");
        assert_eq!(refused.close, Some(CLOSE_REPLAY));
        assert_eq!(refused.error.code, ErrorCode::Unauthorized);
        assert!(first_rx.try_recv().is_err(), "a refusal replaces nothing: the first connection stays");
        // The same nonce for another device, or another key for the same device, is a different entry.
        assert!(authenticated(&hub, Role::Ctrl, "dev-d", credential(3, 1, ts)).is_ok());
        // Inside the window a fresh nonce is fine; past the window the old nonce is forgotten.
        assert!(authenticated(&hub, Role::Ctrl, "dev-c", credential(3, 2, ts + 1)).is_ok());
        now.store(ts + HELLO_AUTH_MAX_SKEW_MS + 1, Ordering::SeqCst);
        assert!(authenticated(&hub, Role::Ctrl, "dev-c", credential(3, 1, ts)).is_ok(), "the entry expired with the statement");
    }

    #[test]
    fn a_plain_hello_of_a_device_with_an_authenticated_socket_is_a_look_alike() {
        // Once a device presented its key, a plain hello under its id is refused (1008 `device key
        // required`): nothing is registered and the device keeps its one authenticated socket.
        let hub = Hub::new();
        let (_ctrl, _ctrl_rx, _) = joined(&hub, Role::Ctrl, "dev-c");
        let (auth_host, mut auth_rx, _) = authenticated(&hub, Role::Host, "dev-h", credential(1, 1, 0)).expect("pins");
        let refused = hub.join(JoinRequest { conn_id: hub.alloc_conn_id(), role: Role::Host, device_id: "dev-h".into(), name: "look-alike".into(), out: Outbound::channel(16).0, credential: None, principal: None }).expect_err("a plain hello of a pinned device is refused");
        assert_eq!((refused.error.code, refused.close.as_deref()), (ErrorCode::Unauthorized, Some(CLOSE_KEY_REQUIRED)));
        assert_eq!(hub.peer_counts(), PeerCounts { host: 1, ctrl: 1, both: 0 }, "the look-alike is not registered");
        assert!(auth_rx.try_recv().is_err(), "the authenticated socket is left alone");
        // The authenticated socket leaves: the pin outlives the connection, so the look-alike
        // is still refused.
        assert!(hub.leave(auth_host));
        assert!(hub.join(JoinRequest { conn_id: hub.alloc_conn_id(), role: Role::Host, device_id: "dev-h".into(), name: "look-alike".into(), out: Outbound::channel(16).0, credential: None, principal: None }).is_err(), "the pin outlives the connection");
        assert!(pinned(&hub, "dev-h").is_some());
    }

    #[test]
    fn the_replay_cache_is_bounded() {
        let (hub, _) = fixed_hub(1_700_000_000_000);
        let mut last = None;
        for i in 0..REPLAY_CAP + 8 {
            let mut nonce = [0u8; 32];
            nonce[..8].copy_from_slice(&(i as u64).to_be_bytes());
            let (id, rx, _) = authenticated(&hub, Role::Ctrl, "dev-c", Credential { key: [3; 32], key_id: "k".into(), nonce, ts: 1_700_000_000_000, session: None }).expect("every nonce is fresh");
            // Each hello replaces the previous connection of the device.
            if let Some((_, mut rx)) = last.take() {
                assert_eq!(close_reason(&mut rx), (1008, CLOSE_REPLACED.to_owned()));
            }
            last = Some((id, rx));
        }
        assert_eq!(hub.lock().replays.len(), REPLAY_CAP, "the entry closest to expiry was evicted");
    }

    #[test]
    fn welcome_carries_the_connection_id_and_no_connection_is_told_of_another() {
        let hub = Hub::new();
        assert_eq!(hub.peer_counts(), PeerCounts::default());

        let (host_id, mut host_rx, welcome) = joined(&hub, Role::Host, "host-a");
        assert_eq!(host_id, 1);
        assert_eq!(welcome, json!({"t":"welcome","connId":1}));
        let (_lone_id, mut lone_rx, lone_welcome) = joined(&hub, Role::Ctrl, "ctrl-x");
        assert_eq!(lone_welcome["connId"], 2);
        let (ctrl_id, mut ctrl_rx, ctrl_welcome) = joined(&hub, Role::Ctrl, "ctrl-a");
        assert_eq!(ctrl_id, 3);
        assert_eq!(ctrl_welcome, json!({"t":"welcome","connId":3}));
        // Nobody is told of anybody: the table writes to a connection only to close it.
        for rx in [&mut host_rx, &mut lone_rx, &mut ctrl_rx] {
            assert!(rx.try_recv().is_err(), "nothing is queued");
        }
        assert_eq!(hub.peer_counts(), PeerCounts { host: 1, ctrl: 2, both: 0 });
    }

    #[test]
    fn outbound_queue_refuses_frames_over_the_byte_budget() {
        let (out, mut rx) = Outbound::channel(OUTBOUND_QUEUE);
        let big = || Message::Text("x".repeat(5 * 1024 * 1024).into());
        for _ in 0..3 {
            assert!(out.try_send(big()), "15 MiB fit under the 16 MiB budget");
        }
        assert!(!out.try_send(big()), "a fourth frame would exceed the budget");
        // Writing one frame to the socket frees its bytes again.
        let drained = rx.try_recv().expect("a queued frame");
        out.written(message_bytes(&drained));
        assert!(out.try_send(big()));
        assert!(matches!(rx.try_recv(), Ok(Message::Text(_))), "the queued frames are still there");
    }


    /// A Hub whose clock reads `ms`; the cell advances it.
    fn fixed_hub(ms: u64) -> (Hub, Arc<AtomicU64>) {
        let cell = Arc::new(AtomicU64::new(ms));
        let c = cell.clone();
        (Hub::with_clock(Arc::new(move || c.load(Ordering::SeqCst))), cell)
    }

    #[test]
    fn leave_removes_the_connection_and_queues_nothing() {
        let hub = Hub::new();
        let (host, mut host_rx, _) = joined(&hub, Role::Host, "host-a");
        let (ctrl, mut ctrl_rx, _) = joined(&hub, Role::Ctrl, "ctrl-a");

        assert!(hub.leave(ctrl));
        assert!(host_rx.try_recv().is_err(), "the remaining connection is told nothing");
        assert!(ctrl_rx.try_recv().is_err(), "the leaver is not told");
        assert_eq!(hub.peer_counts(), PeerCounts { host: 1, ctrl: 0, both: 0 });

        // Leaving twice, or a connection that never said hello, changes nothing.
        assert!(!hub.leave(ctrl));
        assert!(!hub.leave(999));
        assert!(host_rx.try_recv().is_err());

        assert!(hub.leave(host));
        assert_eq!(hub.peer_counts(), PeerCounts::default());
    }

    #[test]
    fn shutdown_queues_a_close_frame_for_every_peer() {
        let hub = Hub::new();
        let (_h, mut h_rx, _) = joined(&hub, Role::Host, "host-a");
        let (_c, mut c_rx, _) = joined(&hub, Role::Ctrl, "ctrl-a");

        assert_eq!(hub.shutdown(), 2);
        assert_eq!(hub.peer_counts(), PeerCounts::default());
        for rx in [&mut h_rx, &mut c_rx] {
            match rx.try_recv().expect("a close frame is queued") {
                Message::Close(Some(frame)) => {
                    assert_eq!(frame.code, AWAY);
                    assert_eq!(frame.reason.as_str(), "hub shutdown");
                }
                other => panic!("expected a close frame, got {other:?}"),
            }
            assert!(matches!(rx.try_recv(), Err(mpsc::error::TryRecvError::Disconnected)));
        }
        assert_eq!(hub.shutdown(), 0);
    }
}
