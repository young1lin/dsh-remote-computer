//! The machine registry, every live stream and the in-memory grants of the Hub (one `Tunnels`
//! per Hub, inside `Hub` so the account store's session endings reach the streams).
//!
//! All methods take the table lock only for a few synchronous `try_send` calls, never across
//! an `.await`: a gate or a browser that stopped reading is closed, never waited for. Every
//! stream remembers the browser session that opened it (`StreamOwner`), so an ended session or
//! a revoked access finds its streams wherever they are queued, and when the sign-in and the
//! access that admitted it end (`StreamEnds`), so a long-lived WebSocket or streamed answer does
//! not outlive them ([`Tunnels::expire_streams`]).
//!
//! Persistence beyond the process is out of scope: a machine's name, capabilities and
//! last-seen time live in memory only; grants live in PostgreSQL (`machine_grants`) or, without
//! it, in the `memory` map that the library API writes.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bytes::Bytes;
use serde::Serialize;
use serde_json::Value;
use sqlx::PgPool;
use tokio::sync::{mpsc, Notify};

use crate::hub::CLOSE_REPLACED;
use crate::proto::ConnId;
use crate::machine_grants::{self, Change, Decision};
use crate::store::StoreError;
use crate::traffic::{Counters, Traffic};
use crate::{log_info, log_warn};

use super::frames::{CloseCode, CloseReason, Credit, Frame, ResponseHead, StreamId};

/// Events one stream's consumer (the browser side) may have queued before the Hub closes it
/// for being slow.
const STREAM_QUEUE: usize = 128;
/// Frames one gate's task may have queued to write.
pub const GATE_QUEUE: usize = 1024;

/// 1008 close reason when the account refused the machine's join (it is removed).
pub const CLOSE_JOIN_REJECTED: &str = "join_rejected: the account did not confirm the join";
/// 1008 close reason when the machine left by its own frame.
pub const CLOSE_MACHINE_LEFT: &str = "machine_left: the machine left this Hub";
/// 1008 close reason when the Hub revoked the machine (the evening decision of 2026-12-03):
/// the gate forgets its pin and device key and does not reconnect.
pub const CLOSE_MACHINE_REVOKED: &str = "machine_revoked: the Hub revoked this machine";

/// What the tunnel task sends to one gate: a frame, a text frame of the connection phase
/// (`machine-confirmed`), or the order to close the tunnel (1008, with the reason and the
/// log's `reason` word).
#[derive(Debug)]
pub enum ToGate {
    Frame(Frame),
    Text(String),
    Close { why: &'static str, reason: &'static str },
}

/// The sending side of one gate's tunnel.
pub type GateSender = mpsc::Sender<ToGate>;

/// The browser session a stream was opened under (what the relay proved).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamOwner {
    pub account_id: i64,
    pub session_hash: [u8; 32],
}

/// When a stream must end: when what admitted it ends (the deployment review of 2026-12-05). The
/// checks of a relayed request run when it opens; a WebSocket or a streamed answer can last far
/// longer, so [`Tunnels::expire_streams`] closes it at these ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamEnds {
    /// The end of the sign-in it was opened under, ms since the epoch: the machine cookie's,
    /// which is the Hub session's or the cookie's cap, whichever comes first. Final: a session
    /// is never extended.
    pub sign_in_ms: u64,
    /// The end of the account's access to the machine (`None`: never). It moves when the account
    /// renews the access, so the sweep reads the grant again before it closes for it.
    pub access_ms: Option<u64>,
}

impl StreamEnds {
    /// Ends for the sign-in `sign_in_ms` and the access a grant decided (`expires_at_ms`).
    pub fn new(sign_in_ms: u64, access_ms: Option<i64>) -> Self {
        StreamEnds { sign_in_ms, access_ms: access_ms.map(|ms| ms.max(0) as u64) }
    }
}

/// The close message of a stream whose sign-in ended.
pub const CLOSE_SIGN_IN_ENDED: &str = "the machine page's sign-in ended; open the machine again from the Hub";
/// The close message of a stream whose access ended.
pub const CLOSE_ACCESS_EXPIRED: &str = "this account's access to the machine expired";

/// What a stream carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    /// An HTTP request and its answer.
    Http,
    /// A WebSocket upgrade and its messages.
    WebSocket,
}

impl StreamKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            StreamKind::Http => "http",
            StreamKind::WebSocket => "websocket",
        }
    }
}

/// What the gate sent for one stream, as the relay handler receives it.
#[derive(Debug, PartialEq, Eq)]
pub enum StreamEvent {
    Head(ResponseHead),
    Data { text: bool, payload: Bytes },
    /// A piece of a WebSocket message whose remaining pieces follow (the contract of
    /// 2026-12-07): the consumer joins the pieces, and the final `data` frame's text bit
    /// decides whether the whole is text. Queued for a WebSocket stream only: an HTTP body has
    /// no message boundary, so a piece there becomes `Data` ([`Tunnels::inbound`]).
    DataMore { payload: Bytes },
    /// The gate finished this direction.
    End,
    /// The stream is over: `by_hub` when the Hub ended it (a revocation, a limit, a timeout,
    /// the tunnel's end), otherwise the gate closed it.
    Closed { reason: CloseReason, by_hub: bool },
}

/// An online machine's tunnel as the relay handlers reach it.
#[derive(Clone, Debug)]
pub struct MachineHandle {
    /// The machine id as registered (the gate's device id).
    pub id: String,
    pub tx: GateSender,
}

/// One machine of the registry as it is listed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineInfo {
    pub id: String,
    pub name: String,
    pub capabilities: Value,
    pub online: bool,
    pub first_seen_at_ms: u64,
    pub last_seen_at_ms: u64,
    /// Live streams right now (0 when offline).
    pub streams: usize,
}

/// The machine a tunnel serves, as the `machine` frame announced it.
pub struct NewMachine<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub capabilities: Value,
}

/// One live stream as the closing filters see it.
#[derive(Debug, Clone, Copy)]
pub struct LiveStream<'a> {
    pub machine: &'a str,
    pub owner: &'a StreamOwner,
    pub kind: StreamKind,
}

/// The sending credit of one stream (the Hub -> gate direction), with the wake-up a sender
/// waits for when the gate has not granted enough yet, and why the Hub closed the stream (the
/// browser side reads it ahead of anything still queued for the stream).
#[derive(Debug)]
pub struct SendCredit {
    credit: Mutex<Credit>,
    notify: Notify,
    closed: AtomicBool,
    reason: std::sync::Mutex<Option<CloseReason>>,
}

/// Why a sender stopped: the stream is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamOver;

impl SendCredit {
    fn new(initial: u32) -> Arc<Self> {
        Arc::new(SendCredit { credit: Mutex::new(Credit::new(initial)), notify: Notify::new(), closed: AtomicBool::new(false), reason: std::sync::Mutex::new(None) })
    }

    /// Wait until `bytes` fit in the credit, then consume them; `Err` once the stream is
    /// over. The waiter registers before it looks, so neither a grant nor the close that lands
    /// in between is ever missed.
    pub async fn acquire(&self, bytes: u64) -> Result<(), StreamOver> {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            if self.is_over() {
                return Err(StreamOver);
            }
            if self.lock_credit().consume(bytes).is_ok() {
                return Ok(());
            }
            notified.await;
        }
    }

    /// The stream is over: a sender waiting for credit stops instead of resuming.
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.notify.notify_one();
    }

    /// The Hub closed the stream for `reason`: like `close`, and the reason stays readable
    /// even when the stream's queue is too full to take the closing event.
    fn close_with(&self, reason: CloseReason) {
        let mut slot = self.reason.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(reason);
        }
        drop(slot);
        self.close();
    }

    /// Why the Hub closed the stream; `None` while it is open or ended by its gate.
    pub fn close_reason(&self) -> Option<CloseReason> {
        self.reason.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// A `credit` frame from the gate.
    fn add(&self, bytes: u32) {
        if self.lock_credit().grant(bytes).is_err() {
            log_warn!("tunnel credit grant overflow ignored bytes={bytes}");
        }
        self.notify.notify_one();
    }

    /// Whether the stream is over.
    pub fn is_over(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// The bytes the Hub may still send on the stream.
    pub fn available(&self) -> u64 {
        self.lock_credit().available()
    }

    fn lock_credit(&self) -> MutexGuard<'_, Credit> {
        self.credit.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A stream the Hub just opened: what the relay handler needs to drive it.
#[derive(Debug)]
pub struct StreamHandle {
    pub id: StreamId,
    pub machine: MachineHandle,
    /// What the gate sends for this stream.
    pub rx: mpsc::Receiver<StreamEvent>,
    /// The credit the Hub may send under.
    pub credit: Arc<SendCredit>,
    /// The traffic counters of this stream's account × machine pair.
    pub counters: Arc<Counters>,
}

/// Why no stream opened.
#[derive(Debug)]
pub enum OpenError {
    /// The machine has no online tunnel.
    Offline,
    /// The tunnel is at `maxStreams`: `id` was reserved so the gate is told with
    /// `open` + `close` `limit`, but nothing was registered.
    Limit { machine: MachineHandle, id: StreamId },
}

/// What became of a frame the gate sent for a stream.
#[derive(Debug, PartialEq, Eq)]
pub enum Inbound {
    /// Queued to the browser side.
    Delivered,
    /// No such stream on this tunnel (never opened, or already closed): ignored.
    Unknown,
    /// The gate broke a rule of this stream and the Hub closed it: it exceeded its credit
    /// (`limit`) or the browser side stopped reading (`aborted`).
    Closed(CloseCode),
}

struct Machine {
    info: MachineInfo,
    conn_id: ConnId,
    tx: Option<GateSender>,
}

struct StreamRow {
    id: u32,
    machine: String,
    owner: StreamOwner,
    kind: StreamKind,
    ends: StreamEnds,
    tx: mpsc::Sender<StreamEvent>,
    /// The credit the gate may send under (the receiver's view): consumed as data arrives,
    /// topped back up with `credit` frames once half is used.
    receive_credit: Credit,
    /// The credit the Hub may send under (the sender's view).
    send_credit: Arc<SendCredit>,
    /// The traffic counters of this stream's account × machine pair.
    counters: Arc<Counters>,
}

impl StreamRow {
    fn live(&self) -> LiveStream<'_> {
        LiveStream { machine: &self.machine, owner: &self.owner, kind: self.kind }
    }
}

#[derive(Clone, Copy, Debug)]
struct MemoryGrant {
    revoked: bool,
    expires_at_ms: Option<i64>,
}

/// Live enter tickets at most; the oldest is dropped past it (a ticket lives a minute).
const MAX_TICKETS: usize = 4096;
/// Live machine cookies at most; the least recently issued is dropped past it.
const MAX_MACHINE_SESSIONS: usize = 65_536;

/// A one-time ticket of the enter route (`/api/v0/machines/<id>/enter`): the right to set the
/// machine cookie of one machine for one Hub session, once, within its time to live.
#[derive(Clone, Debug)]
pub struct Ticket {
    pub machine_id: String,
    /// The Hub session the ticket was issued under (the hash of its cookie value).
    pub session_hash: [u8; 32],
    pub account_id: i64,
    /// The IP the enter came from: the ticket redeems only from it (2026-12-03).
    pub ip: IpAddr,
    expires_at: std::time::Instant,
}

impl Ticket {
    /// A ticket for the session behind `owner` (what the enter route proved), from `ip`.
    pub fn new(machine_id: &str, owner: &StreamOwner, ip: IpAddr) -> Self {
        Ticket { machine_id: machine_id.to_owned(), session_hash: owner.session_hash, account_id: owner.account_id, ip, expires_at: std::time::Instant::now() }
    }
}

/// What the machine Host's cookie (`drc_machine_session`) resolves to: the Hub session it
/// was issued for, so an ended session or a revoked grant still refuse.
#[derive(Clone, Debug)]
pub struct MachineSession {
    pub machine_id: String,
    pub session_hash: [u8; 32],
    pub account_id: i64,
    /// The IP the enter came from: a relayed request from another IP answers `ip_changed`
    /// (2026-12-03), the cookie stays valid for the device that entered.
    pub ip: IpAddr,
    /// When the cookie stops working, on the Hub's clock: the Hub session's end or, after the
    /// redemption, the cap of [`super::TunnelConfig::machine_cookie_ttl`] (the trust's end on a
    /// trusted device, 2026-12-16), whichever comes first.
    pub expires_at_ms: u64,
}

/// The oldest entry of a sequenced table (issued first).
fn oldest<T>(table: &BTreeMap<String, (T, u64)>) -> Option<String> {
    table.iter().min_by_key(|(_, (_, seq))| *seq).map(|(key, _)| key.clone())
}

#[derive(Default)]
struct Table {
    machines: BTreeMap<String, Machine>,
    streams: BTreeMap<(String, u32), StreamRow>,
    next_stream: u32,
    memory: BTreeMap<(String, i64), MemoryGrant>,
    /// Outstanding enter tickets and their issue order.
    tickets: BTreeMap<String, (Ticket, u64)>,
    /// The machine cookies this Hub issued, by their value, and their issue order.
    machine_sessions: BTreeMap<String, (MachineSession, u64)>,
    next_seq: u64,
}

/// The registry. Clones share the table.
#[derive(Clone)]
pub struct Tunnels {
    table: Arc<Mutex<Table>>,
    traffic: Arc<Traffic>,
    bus: Arc<crate::bus::Bus>,
    sampler: Arc<crate::traffic_sampler::Sampler>,
}

impl Default for Tunnels {
    fn default() -> Self {
        Self::new()
    }
}

impl Tunnels {
    pub fn new() -> Self {
        let traffic = Arc::new(Traffic::default());
        let sampler = Arc::new(crate::traffic_sampler::Sampler::new(traffic.clone()));
        Tunnels { table: Arc::new(Mutex::new(Table::default())), traffic, bus: Arc::new(crate::bus::Bus::default()), sampler }
    }

    /// The live traffic sampler (the bus traffic topic's rings and rates).
    pub fn sampler(&self) -> Arc<crate::traffic_sampler::Sampler> {
        self.sampler.clone()
    }

    /// The traffic registry (per-account × machine byte counters).
    pub fn traffic(&self) -> Arc<Traffic> {
        self.traffic.clone()
    }

    /// The per-account browser event bus (docs/designs/hub-event-bus-2026-12-07.md): the
    /// producers publish to it, GET /api/v0/bus subscribes, kick_session and the expiry sweep
    /// close its connections.
    pub fn bus(&self) -> Arc<crate::bus::Bus> {
        self.bus.clone()
    }

    /// The in-memory grants of an account (the tests and the mode without PostgreSQL): the
    /// machine ids with their expiry.
    pub fn memory_grants_of(&self, account_id: i64) -> Vec<(String, Option<u64>)> {
        self.lock().memory.iter()
            .filter(|((_, a), grant)| *a == account_id && !grant.revoked)
            .map(|((m, _), grant)| (m.clone(), grant.expires_at_ms.map(|ms| ms.max(0) as u64)))
            .collect()
    }

    /// The tunnel `conn_id` serves `machine` from now on. One tunnel per machine id: a tunnel
    /// already online for the id is closed (`replaced by a new connection`) and its streams end
    /// (`aborted`). A machine seen before (offline since) keeps its first-seen time.
    pub fn register(&self, conn_id: ConnId, machine: NewMachine<'_>, tx: GateSender, now_ms: u64) {
        let mut table = self.lock();
        let id = machine.id.to_owned();
        let replaced = match table.machines.get_mut(&id) {
            Some(old) => {
                let previous = (old.tx.take(), old.conn_id);
                old.conn_id = conn_id;
                old.tx = Some(tx);
                old.info.name = machine.name.to_owned();
                old.info.capabilities = machine.capabilities;
                old.info.online = true;
                old.info.last_seen_at_ms = now_ms;
                match previous {
                    (Some(old_tx), old_conn) if old_conn != conn_id => Some(old_tx),
                    _ => None,
                }
            }
            None => {
                table.machines.insert(
                    id.clone(),
                    Machine {
                        info: MachineInfo {
                            id: id.clone(),
                            name: machine.name.to_owned(),
                            capabilities: machine.capabilities,
                            online: true,
                            first_seen_at_ms: now_ms,
                            last_seen_at_ms: now_ms,
                            streams: 0,
                        },
                        conn_id,
                        tx: Some(tx),
                    },
                );
                None
            }
        };
        if let Some(old_tx) = replaced {
            let _ = old_tx.try_send(ToGate::Close { why: CLOSE_REPLACED, reason: "replaced" });
            let closed = close_where(&mut table, |row| row.machine == id, CloseReason::new(CloseCode::Aborted, "replaced by a new connection"));
            log_info!("tunnel replaced machine={id} old_conn={conn_id} streams_closed={closed}");
        }
    }

    /// The tunnel of `conn_id` ended: its machine is offline from now and its streams end
    /// (`aborted`). `false` when this connection serves no machine (it was replaced already).
    pub fn offline(&self, conn_id: ConnId, now_ms: u64) -> bool {
        let mut table = self.lock();
        let Some(id) = table.machines.iter().find(|(_, m)| m.conn_id == conn_id && m.tx.is_some()).map(|(id, _)| id.clone()) else { return false };
        let closed = close_where(&mut table, |row| row.machine == id, CloseReason::new(CloseCode::Aborted, "machine offline"));
        let machine = table.machines.get_mut(&id).expect("found above");
        machine.tx = None;
        machine.info.online = false;
        machine.info.last_seen_at_ms = now_ms;
        machine.info.streams = 0;
        log_info!("tunnel offline machine={id} conn={conn_id} streams_closed={closed}");
        true
    }

    /// The canonical id of a Host label: the registered machine whose id matches the label
    /// case-insensitively (browsers lowercase Host), else the label itself.
    pub fn canonical(&self, label: &str) -> String {
        self.lock().machines.keys().find(|id| id.eq_ignore_ascii_case(label)).cloned().unwrap_or_else(|| label.to_owned())
    }

    /// One machine as listed (`None` when this Hub never saw the id).
    pub fn machine(&self, id: &str) -> Option<MachineInfo> {
        self.lock().machines.get(id).map(|m| m.info.clone())
    }

    /// Every machine, by id.
    pub fn machines(&self) -> Vec<MachineInfo> {
        self.lock().machines.values().map(|m| m.info.clone()).collect()
    }

    /// The live tunnel of an online machine, case-insensitive on the id.
    pub fn handle(&self, id: &str) -> Option<MachineHandle> {
        let table = self.lock();
        let machine = table.machines.values().find(|m| m.info.online && m.info.id.eq_ignore_ascii_case(id))?;
        Some(MachineHandle { id: machine.info.id.clone(), tx: machine.tx.clone()? })
    }

    /// Live streams of the machine right now.
    pub fn stream_count(&self, machine_id: &str) -> usize {
        self.lock().streams.values().filter(|row| row.machine.eq_ignore_ascii_case(machine_id)).count()
    }

    /// Open a stream on the machine's tunnel. Over `max_streams` nothing is registered and
    /// the reserved id comes back with the handle, for `open` + `close` `limit`.
    pub fn open_stream(&self, machine_id: &str, owner: StreamOwner, kind: StreamKind, ends: StreamEnds, max_streams: u32, initial_credit: u32) -> Result<StreamHandle, OpenError> {
        let mut table = self.lock();
        let Some(machine) = table.machines.values().find(|m| m.info.online && m.info.id.eq_ignore_ascii_case(machine_id)) else { return Err(OpenError::Offline) };
        let handle = MachineHandle { id: machine.info.id.clone(), tx: machine.tx.clone().expect("an online machine has a sender") };
        let live = table.streams.values().filter(|row| row.machine == handle.id).count();
        let id = alloc_stream_id(&mut table);
        if live >= max_streams as usize {
            log_warn!("tunnel limit machine={} streams={live} max_streams={max_streams} refused", handle.id);
            return Err(OpenError::Limit { machine: handle, id });
        }
        let (tx, rx) = mpsc::channel(STREAM_QUEUE);
        let send_credit = SendCredit::new(initial_credit);
        let account_id = owner.account_id;
        let counters = self.traffic.entry(account_id, &handle.id);
        table.streams.insert(
            (handle.id.clone(), id.get()),
            StreamRow { id: id.get(), machine: handle.id.clone(), owner, kind, ends, tx, receive_credit: Credit::new(initial_credit), send_credit: send_credit.clone(), counters: counters.clone() },
        );
        table.machines.get_mut(&handle.id).expect("found above").info.streams = live + 1;
        log_info!("tunnel stream opened machine={} stream={} kind={} account={account_id}", handle.id, id, kind.as_str());
        Ok(StreamHandle { id, machine: handle, rx, credit: send_credit, counters })
    }

    /// A frame the gate sent for one of its streams (head, data, data-more, end). Data and
    /// pieces consume the gate's credit and earn it `credit` frames back; a gate over its
    /// credit, or a browser side that stopped reading, closes the stream.
    pub fn inbound(&self, machine_id: &str, stream: u32, event: StreamEvent) -> Inbound {
        let mut table = self.lock();
        let key = (machine_id.to_owned(), stream);
        let Some(row) = table.streams.get_mut(&key) else { return Inbound::Unknown };
        // An HTTP body has no message boundary, so a piece means the same as a data frame there
        // (the contract of 2026-12-07): the gates never send one, and no body reader meets one.
        let event = match event {
            StreamEvent::DataMore { payload } if row.kind == StreamKind::Http => StreamEvent::Data { text: false, payload },
            event => event,
        };
        let mut grant = None;
        // A piece takes credit exactly like the data it stands for.
        if let StreamEvent::Data { payload, .. } | StreamEvent::DataMore { payload } = &event {
            row.counters.tunnel_in.fetch_add(payload.len() as u64, Ordering::Relaxed);
            match row.receive_credit.consume(payload.len() as u64) {
                Ok(()) => grant = row.receive_credit.take_grant(),
                Err(e) => {
                    log_warn!("tunnel credit exceeded machine={machine_id} stream={stream} error=\"{e}\"");
                    close_row(&mut table, &key, CloseReason::new(CloseCode::Limit, "the gate sent more than its credit"), true);
                    return Inbound::Closed(CloseCode::Limit);
                }
            }
        }
        if row.tx.try_send(event).is_err() {
            close_row(&mut table, &key, CloseReason::new(CloseCode::Aborted, "the browser side stopped reading"), true);
            return Inbound::Closed(CloseCode::Aborted);
        }
        let Some(bytes) = grant else { return Inbound::Delivered };
        // The grant goes out after the event: a gate that never sees it merely pauses.
        if let Some(tx) = table.machines.get(&key.0).and_then(|m| m.tx.clone()) {
            let _ = tx.try_send(ToGate::Frame(Frame::Credit { stream: StreamId::new(stream).expect("a registered id is non-zero"), bytes }));
        }
        Inbound::Delivered
    }

    /// A `credit` frame from the gate: more the Hub may send on the stream. `false` for no such
    /// stream (ignored).
    pub fn credit(&self, machine_id: &str, stream: u32, bytes: u32) -> bool {
        let table = self.lock();
        match table.streams.get(&(machine_id.to_owned(), stream)) {
            Some(row) => {
                row.send_credit.add(bytes);
                true
            }
            None => false,
        }
    }

    /// The stream is over from the Hub's side too: the browser side learns `reason` and the
    /// gate gets `close` (the gate's own `close` is passed through the same door). `false` when
    /// no such stream was live.
    pub fn close_stream(&self, machine_id: &str, stream: u32, reason: CloseReason, by_hub: bool) -> bool {
        let mut table = self.lock();
        let key = (machine_id.to_owned(), stream);
        if !table.streams.contains_key(&key) {
            return false;
        }
        close_row(&mut table, &key, reason, by_hub);
        true
    }

    /// Close every live stream `matches` selects, on every machine, with `reason`: the gates
    /// get `close`, the browser bodies end. Returns how many closed.
    pub fn close_streams_where(&self, matches: impl Fn(LiveStream<'_>) -> bool, reason: CloseReason) -> usize {
        let mut table = self.lock();
        let closed = close_where(&mut table, |row| matches(row.live()), reason.clone());
        if closed > 0 {
            log_info!("tunnel streams closed count={closed} code={} reason=\"{}\"", reason.code.as_str(), reason.message);
        }
        closed
    }

    /// Every live stream opened under the account session `hash` (the session ended).
    /// Issue `ticket` for its session: it may be redeemed within `ttl`, once. Returns the
    /// ticket value (32 random bytes, base64url), which is never logged.
    pub fn issue_ticket(&self, mut ticket: Ticket, ttl: std::time::Duration) -> String {
        ticket.expires_at = std::time::Instant::now() + ttl;
        let mut table = self.lock();
        table.tickets.retain(|_, (ticket, _)| ticket.expires_at > std::time::Instant::now());
        while table.tickets.len() >= MAX_TICKETS {
            if let Some(oldest) = oldest(&table.tickets) {
                table.tickets.remove(&oldest);
            }
        }
        let value = crate::sessions::new_cookie_value();
        let seq = table.next_seq;
        table.next_seq += 1;
        table.tickets.insert(value.clone(), (ticket, seq));
        value
    }

    /// Redeem `value` (single use): `None` for an unknown, used or expired ticket.
    pub fn take_ticket(&self, value: &str) -> Option<Ticket> {
        let mut table = self.lock();
        match table.tickets.remove(value) {
            Some((ticket, _)) if ticket.expires_at > std::time::Instant::now() => Some(ticket),
            _ => None,
        }
    }

    /// The machine cookie `token` resolves to from now on (an older mapping of the same token
    /// is gone).
    pub fn bind_machine_session(&self, token: String, session: MachineSession) {
        let mut table = self.lock();
        table.machine_sessions.remove(&token);
        while table.machine_sessions.len() >= MAX_MACHINE_SESSIONS {
            if let Some(oldest) = oldest(&table.machine_sessions) {
                table.machine_sessions.remove(&oldest);
            }
        }
        let seq = table.next_seq;
        table.next_seq += 1;
        table.machine_sessions.insert(token, (session, seq));
    }

    /// What the machine cookie `token` names.
    pub fn machine_session(&self, token: &str) -> Option<MachineSession> {
        self.lock().machine_sessions.get(token).map(|(session, _)| session.clone())
    }

    /// The cookie `token` names nothing from now on (its Hub session ended, or the browser
    /// entered again and replaced it).
    pub fn forget_machine_session(&self, token: &str) {
        self.lock().machine_sessions.remove(token);
    }

    /// The Hub session `hash` ended: its machine cookies end with it. Returns how many.
    pub fn end_machine_sessions_of(&self, hash: &[u8; 32]) -> usize {
        let mut table = self.lock();
        let gone: Vec<String> = table.machine_sessions.iter().filter(|(_, (session, _))| session.session_hash == *hash).map(|(token, _)| token.clone()).collect();
        for token in &gone {
            table.machine_sessions.remove(token);
        }
        gone.len()
    }

    pub fn close_streams_of_session(&self, hash: &[u8; 32], reason: CloseReason) -> usize {
        let closed = self.close_streams_where(|live| live.owner.session_hash == *hash, reason);
        // The session ended: the machine cookies issued under it name nothing from now on.
        let cookies = self.end_machine_sessions_of(hash);
        if cookies > 0 {
            log_info!("tunnel machine cookies ended count={cookies}");
        }
        closed
    }

    /// Every live stream an account holds on a machine (`machine revoke`), the machine id
    /// matched case-insensitively like a Host label.
    pub fn close_streams_of_grant(&self, machine_id: &str, account_id: i64, reason: CloseReason) -> usize {
        self.close_streams_where(|live| live.owner.account_id == account_id && live.machine.eq_ignore_ascii_case(machine_id), reason)
    }

    /// A NOTIFY from `machine_grants`: a revoked pair loses its live streams at once and its
    /// gate is told `access-revoked`. Returns how many streams closed. A row this Hub wrote
    /// itself (`by` `web` or `machine`) already closed them and told the gate before the NOTIFY
    /// comes back, so nothing is told twice.
    pub fn on_grant_change(&self, change: &Change) -> usize {
        if !change.revoked || matches!(change.by.as_deref(), Some("web") | Some("machine")) {
            return 0;
        }
        let reason = if change.by.as_deref() == Some(machine_grants::BY_ACCOUNT_DELETE) { "account deleted" } else { "machine grant revoked" };
        self.revoke_access(&change.machine_id, change.account_id, change.account_name.as_deref().unwrap_or(&change.account_id.to_string()), reason).0
    }

    /// Mutual revocation (the evening decision of 2026-12-03), the Hub's side of every end of
    /// an account's access: the account's live streams to the machine close with `revoked`
    /// (`reason` is the close message), and the machine's live gate gets the text frame
    /// `access-revoked` with the account's id and display name. Returns how many streams
    /// closed and whether the gate was told.
    pub fn revoke_access(&self, machine_id: &str, account_id: i64, account: &str, reason: &str) -> (usize, bool) {
        let closed = self.close_streams_of_grant(machine_id, account_id, CloseReason::new(CloseCode::Revoked, reason));
        let frame = super::ConnectionMessage::AccessRevoked { account: account_id.to_string(), name: account.to_owned() };
        let told = self.send_text(machine_id, serde_json::to_string(&frame).expect("access-revoked serializes"));
        (closed, told)
    }

    /// The accounts whose machines list holds this machine: its non-revoked grants (an expired
    /// grant included, listed as expired) plus the issuers of its pending joins - exactly the
    /// audience of GET /api/v0/machines for the machine. Best-effort: a store that does not
    /// answer returns the empty audience.
    pub async fn presence_audience(pool: &PgPool, machine_id: &str) -> Vec<i64> {
        let mut accounts: Vec<i64> = sqlx::query_scalar("SELECT account_id FROM machine_grants WHERE machine_id = $1 AND revoked_at IS NULL")
            .bind(machine_id)
            .fetch_all(pool)
            .await
            .unwrap_or_default();
        let pending: Vec<i64> = sqlx::query_scalar("SELECT account_id FROM machine_join_tickets WHERE machine_id = $1 AND confirmed_at_ms IS NULL")
            .bind(machine_id)
            .fetch_all(pool)
            .await
            .unwrap_or_default();
        accounts.extend(pending);
        accounts.sort_unstable();
        accounts.dedup();
        accounts
    }

    /// Publish a presence event to every account that holds the machine in its machines list
    /// (the presence producer of docs/designs/hub-event-bus-2026-12-07.md, section 6).
    pub async fn publish_presence(&self, pool: Option<&PgPool>, machine_id: &str, event: serde_json::Value) {
        let Some(pool) = pool else { return };
        let audience = Self::presence_audience(pool, machine_id).await;
        self.publish_presence_to(&audience, event);
    }

    /// Publish a presence event to a known audience - one captured BEFORE a mutation removed
    /// the grants (a leave, a revoke), so the former holders still hear of it.
    pub fn publish_presence_to(&self, accounts: &[i64], event: serde_json::Value) {
        for account in accounts {
            self.bus.publish_text(*account, event.clone());
        }
    }

    /// One account's access to a machine ended (a revoke): its presence subscription of the
    /// machine goes and its channel is told to refetch the machines list. The bus stays open;
    /// the account's own traffic continues regardless of the grant state.
    pub fn revoke_presence(&self, machine_id: &str, account_id: i64, now_ms: u64) {
        self.bus.revoke_machine(account_id, machine_id);
        self.bus.publish_text(account_id, serde_json::json!({ "t": "presence.invalidate", "machineId": machine_id, "at": now_ms }));
    }

    /// The in-memory grant store of a Hub without PostgreSQL: grant access until
    /// `expires_at_ms` (`None`: never). There is no level (the owner's decision of 2026-12-03).
    pub fn grant_memory(&self, machine_id: &str, account_id: i64, expires_at_ms: Option<i64>) {
        self.lock().memory.insert((machine_id.to_owned(), account_id), MemoryGrant { revoked: false, expires_at_ms });
    }

    /// The in-memory grant store: revoke the pair (`false` when it was not granted).
    pub fn revoke_memory(&self, machine_id: &str, account_id: i64) -> bool {
        let mut table = self.lock();
        match table.memory.get_mut(&(machine_id.to_owned(), account_id)) {
            Some(grant) if !grant.revoked => {
                grant.revoked = true;
                true
            }
            _ => false,
        }
    }

    /// What the newest grant of the pair says: the table when there is a pool, the memory
    /// map otherwise.
    pub async fn decide(&self, pool: Option<&PgPool>, machine_id: &str, account_id: i64, now_ms: u64) -> Result<Decision, StoreError> {
        match pool {
            Some(pool) => machine_grants::lookup(pool, machine_id, account_id, now_ms).await,
            None => Ok(self.lock().memory.get(&(machine_id.to_owned(), account_id)).map_or(Decision::None, |grant| {
                if grant.revoked {
                    Decision::Revoked
                } else if machine_grants::is_expired(grant.expires_at_ms, now_ms) {
                    Decision::Expired
                } else {
                    Decision::Granted { expires_at_ms: grant.expires_at_ms }
                }
            })),
        }
    }

    /// Close the live streams whose sign-in or access ended by `now_ms`, with `revoked`: the gate
    /// gets `close`, a browser WebSocket closes with 1008 and the message, a streamed answer is cut.
    /// A sign-in end is final. An access end is read again from the grants first, once per
    /// machine and account: a renewed access moves the end of the pair's streams instead, and a
    /// grant store that cannot answer closes them (the end the Hub knows has passed). The Hub's
    /// sweep runs this every few seconds. Returns how many streams closed.
    pub async fn expire_streams(&self, pool: Option<&PgPool>, now_ms: u64) -> usize {
        let mut ended_sign_in = Vec::new();
        let mut ended_access = BTreeSet::new();
        {
            let table = self.lock();
            for (key, row) in &table.streams {
                if row.ends.sign_in_ms <= now_ms {
                    ended_sign_in.push(key.clone());
                } else if row.ends.access_ms.is_some_and(|ends| ends <= now_ms) {
                    ended_access.insert((row.machine.clone(), row.owner.account_id));
                }
            }
        }
        let mut closed = 0;
        if !ended_sign_in.is_empty() {
            let mut table = self.lock();
            for key in &ended_sign_in {
                if table.streams.contains_key(key) {
                    close_row(&mut table, key, CloseReason::new(CloseCode::Revoked, CLOSE_SIGN_IN_ENDED), true);
                    closed += 1;
                }
            }
            log_info!("tunnel streams expired count={closed} reason=sign_in_ended");
        }
        for (machine_id, account_id) in ended_access {
            let renewed = match self.decide(pool, &machine_id, account_id, now_ms).await {
                Ok(Decision::Granted { expires_at_ms }) => Some(expires_at_ms.map(|ms| ms.max(0) as u64)),
                Ok(_) => None,
                Err(e) => {
                    log_warn!("tunnel stream expiry could not read the grant machine={machine_id} account={account_id} error=\"{e}\"; its streams close");
                    None
                }
            };
            match renewed {
                Some(access_ms) => {
                    let mut table = self.lock();
                    for row in table.streams.values_mut().filter(|row| row.owner.account_id == account_id && row.machine == machine_id) {
                        row.ends.access_ms = access_ms;
                    }
                    log_info!("tunnel stream access renewed machine={machine_id} account={account_id} until_ms={}", access_ms.map_or("never".to_owned(), |ms| ms.to_string()));
                    self.bus.publish_text(account_id, serde_json::json!({ "t": "presence.invalidate", "machineId": machine_id, "at": now_ms }));
                }
                None => {
                    let mut table = self.lock();
                    let gone = close_where(&mut table, |row| row.owner.account_id == account_id && row.machine == machine_id && row.ends.access_ms.is_some_and(|ends| ends <= now_ms), CloseReason::new(CloseCode::Revoked, CLOSE_ACCESS_EXPIRED));
                    log_info!("tunnel streams expired machine={machine_id} account={account_id} count={gone} reason=access_expired");
                    closed += gone;
                    self.bus.publish_text(account_id, serde_json::json!({ "t": "presence.invalidate", "machineId": machine_id, "at": now_ms }));
                }
            }
        }
        closed
    }

    /// Forget the machine (it left, or its join was refused): its live streams end (`revoked`),
    /// its machine cookies name nothing from now on, the registry no longer lists it, and the
    /// tunnel of its live connection - if any - comes back for the caller to close.
    pub fn forget_machine(&self, machine_id: &str) -> Option<GateSender> {
        let mut table = self.lock();
        let closed = close_where(&mut table, |row| row.machine.eq_ignore_ascii_case(machine_id), CloseReason::new(CloseCode::Revoked, "machine removed"));
        let before = table.machine_sessions.len();
        table.machine_sessions.retain(|_, (session, _)| !session.machine_id.eq_ignore_ascii_case(machine_id));
        let cookies = before - table.machine_sessions.len();
        let known = table.machines.keys().find(|id| id.eq_ignore_ascii_case(machine_id)).cloned();
        let gone = known.and_then(|id| table.machines.remove(&id));
        log_info!("tunnel machine forgotten machine={machine_id} was_known={} streams_closed={closed} cookies_ended={cookies}", gone.is_some());
        gone.and_then(|machine| machine.tx)
    }

    /// Queue a text frame of the connection phase for the machine's live tunnel (`false` when
    /// it is offline or the queue is full).
    pub fn send_text(&self, machine_id: &str, text: String) -> bool {
        let Some(tx) = self.handle(machine_id).map(|handle| handle.tx) else { return false };
        let queued = tx.try_send(ToGate::Text(text)).is_ok();
        if !queued {
            log_warn!("tunnel text frame not queued machine={machine_id}");
        }
        queued
    }

    /// Every live stream with its machine, for the logs and the tests.
    pub fn live_streams(&self) -> Vec<(String, u32, StreamOwner, StreamKind)> {
        self.lock().streams.values().map(|row| (row.machine.clone(), row.id, row.owner.clone(), row.kind)).collect()
    }

    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The next stream id: from 1, never 0 and never one a live stream holds.
fn alloc_stream_id(table: &mut Table) -> StreamId {
    loop {
        table.next_stream = table.next_stream.wrapping_add(1).max(1);
        if !table.streams.values().any(|row| row.id == table.next_stream) {
            return StreamId::new(table.next_stream).expect("next_stream is kept at 1 or above");
        }
    }
}

fn close_where(table: &mut Table, matches: impl Fn(&StreamRow) -> bool, reason: CloseReason) -> usize {
    let keys: Vec<(String, u32)> = table.streams.iter().filter(|(_, row)| matches(row)).map(|(key, _)| key.clone()).collect();
    for key in &keys {
        close_row(table, key, reason.clone(), true);
    }
    keys.len()
}

/// Remove the stream, end its browser side and tell its gate.
fn close_row(table: &mut Table, key: &(String, u32), reason: CloseReason, by_hub: bool) {
    if let Some(row) = table.streams.remove(key) {
        row.send_credit.close_with(reason.clone());
        let _ = row.tx.try_send(StreamEvent::Closed { reason: reason.clone(), by_hub });
        if let Some(machine) = table.machines.get_mut(&row.machine) {
            machine.info.streams = machine.info.streams.saturating_sub(1);
            if let Some(tx) = &machine.tx {
                let _ = tx.try_send(ToGate::Frame(Frame::Close { stream: StreamId::new(key.1).expect("a registered id is non-zero"), reason }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MACHINE: &str = "dsh-0123456789ab";

    fn owner(account_id: i64) -> StreamOwner {
        StreamOwner { account_id, session_hash: [account_id as u8; 32] }
    }

    /// The machine online on a fake gate; the receiver is what the gate would be sent.
    fn online(tunnels: &Tunnels) -> mpsc::Receiver<ToGate> {
        let (tx, rx) = mpsc::channel(GATE_QUEUE);
        tunnels.register(1, NewMachine { id: MACHINE, name: "test", capabilities: Value::Null }, tx, 0);
        rx
    }

    fn open(tunnels: &Tunnels, account_id: i64, kind: StreamKind, ends: StreamEnds) -> StreamHandle {
        tunnels.open_stream(MACHINE, owner(account_id), kind, ends, 8, 65_536).expect("the stream opens")
    }

    /// How the Hub closed the stream, if it did.
    fn closed(handle: &mut StreamHandle) -> Option<CloseReason> {
        match handle.rx.try_recv() {
            Ok(StreamEvent::Closed { reason, by_hub: true }) => Some(reason),
            _ => None,
        }
    }

    /// The `credit` amounts the gate was sent so far.
    fn gate_credits(gate: &mut mpsc::Receiver<ToGate>) -> Vec<u32> {
        let mut credits = Vec::new();
        while let Ok(sent) = gate.try_recv() {
            if let ToGate::Frame(Frame::Credit { bytes, .. }) = sent {
                credits.push(bytes);
            }
        }
        credits
    }

    /// The `close` frames the gate was sent so far.
    fn gate_closes(gate: &mut mpsc::Receiver<ToGate>) -> Vec<CloseReason> {
        let mut closes = Vec::new();
        while let Ok(sent) = gate.try_recv() {
            if let ToGate::Frame(Frame::Close { reason, .. }) = sent {
                closes.push(reason);
            }
        }
        closes
    }

    #[tokio::test]
    async fn a_stream_ends_with_the_sign_in_that_opened_it() {
        let tunnels = Tunnels::new();
        let mut gate = online(&tunnels);
        tunnels.grant_memory(MACHINE, 7, None);
        let mut stream = open(&tunnels, 7, StreamKind::WebSocket, StreamEnds::new(1_000, None));
        assert_eq!(tunnels.expire_streams(None, 999).await, 0);
        assert!(closed(&mut stream).is_none());
        assert_eq!(tunnels.expire_streams(None, 1_000).await, 1);
        let reason = closed(&mut stream).expect("the Hub closed the stream");
        assert_eq!((reason.code, reason.message.as_str()), (CloseCode::Revoked, CLOSE_SIGN_IN_ENDED));
        assert_eq!(gate_closes(&mut gate), vec![reason]);
        assert_eq!(tunnels.live_streams().len(), 0);
    }

    #[tokio::test]
    async fn a_renewed_access_moves_the_end_of_its_streams_and_an_ended_one_closes_them() {
        let tunnels = Tunnels::new();
        let mut gate = online(&tunnels);
        tunnels.grant_memory(MACHINE, 7, Some(1_000));
        let mut page = open(&tunnels, 7, StreamKind::WebSocket, StreamEnds::new(10_000, Some(1_000)));
        let mut body = open(&tunnels, 7, StreamKind::Http, StreamEnds::new(10_000, Some(1_000)));
        // Another account's stream on the same machine, with an access that never ends.
        tunnels.grant_memory(MACHINE, 8, None);
        let mut other = open(&tunnels, 8, StreamKind::WebSocket, StreamEnds::new(10_000, None));

        tunnels.grant_memory(MACHINE, 7, Some(5_000));
        assert_eq!(tunnels.expire_streams(None, 1_000).await, 0, "renewed before its end");
        assert_eq!(tunnels.expire_streams(None, 4_999).await, 0, "the new end is not reached");
        assert!(closed(&mut page).is_none() && closed(&mut body).is_none());

        assert_eq!(tunnels.expire_streams(None, 5_000).await, 2);
        for stream in [&mut page, &mut body] {
            let reason = closed(stream).expect("the Hub closed the stream");
            assert_eq!((reason.code, reason.message.as_str()), (CloseCode::Revoked, CLOSE_ACCESS_EXPIRED));
        }
        assert_eq!(gate_closes(&mut gate).len(), 2);
        assert!(closed(&mut other).is_none(), "another account's stream lives on");
        assert_eq!(tunnels.live_streams().len(), 1);
    }

    /// The message pieces of the contract of 2026-12-07 as the registry sees them: a piece
    /// reaches a WebSocket stream's consumer as a piece, takes credit like data and earns the
    /// gate its `credit` frame back; past the credit it closes the stream with `limit`, like
    /// data; on an HTTP stream it is body bytes, so no body reader ever meets a piece.
    #[tokio::test]
    async fn a_piece_takes_credit_like_data_and_is_body_bytes_on_an_http_stream() {
        let tunnels = Tunnels::new();
        let mut gate = online(&tunnels);
        let mut page = open(&tunnels, 7, StreamKind::WebSocket, StreamEnds::new(10_000, None));
        let mut body = open(&tunnels, 7, StreamKind::Http, StreamEnds::new(10_000, None));
        let piece = Bytes::from_static(b"ab");
        let piece_stream = page.id.get();

        // Half the window in pieces: the grant comes back after the event, as for data.
        assert_eq!(tunnels.inbound(MACHINE, piece_stream, StreamEvent::DataMore { payload: piece.clone() }), Inbound::Delivered);
        assert_eq!(tunnels.inbound(MACHINE, piece_stream, StreamEvent::DataMore { payload: Bytes::from(vec![0; 32_766]) }), Inbound::Delivered);
        assert_eq!(page.rx.try_recv().expect("the first piece"), StreamEvent::DataMore { payload: piece.clone() });
        assert!(matches!(page.rx.try_recv(), Ok(StreamEvent::DataMore { payload }) if payload.len() == 32_766));
        assert_eq!(gate_credits(&mut gate), [32_768], "half the 64 KiB window consumed in pieces: one grant tops it up, sent after the piece");
        // The stream's other direction is untouched by a piece.
        assert_eq!(page.credit.available(), 65_536);

        // The final data frame is the consumer's to join; the registry only passes it on.
        assert_eq!(tunnels.inbound(MACHINE, piece_stream, StreamEvent::Data { text: true, payload: piece.clone() }), Inbound::Delivered);
        assert_eq!(page.rx.try_recv().expect("the last piece"), StreamEvent::Data { text: true, payload: piece });
        // Past the credit (32_766 left, 65_537 asked): the stream closes with limit, as for data.
        assert_eq!(tunnels.inbound(MACHINE, piece_stream, StreamEvent::DataMore { payload: Bytes::from(vec![0; 65_537]) }), Inbound::Closed(CloseCode::Limit));
        assert!(matches!(closed(&mut page), Some(reason) if reason.code == CloseCode::Limit));
        assert!(gate_closes(&mut gate).iter().any(|reason| reason.code == CloseCode::Limit));

        // An HTTP stream: a piece is body bytes, with the credit accounted the same way.
        assert_eq!(tunnels.inbound(MACHINE, body.id.get(), StreamEvent::DataMore { payload: Bytes::from_static(b"fir") }), Inbound::Delivered);
        assert_eq!(body.rx.try_recv().expect("the piece as body bytes"), StreamEvent::Data { text: false, payload: Bytes::from_static(b"fir") });
        assert!(matches!(body.rx.try_recv(), Err(_)), "nothing else was queued");
        assert_eq!(body.credit.available(), 65_536, "the Hub's own sending credit is not the gate's");
        assert!(tunnels.live_streams().iter().any(|(_, id, _, _)| *id == body.id.get()), "the body stream lives on");
    }

    #[tokio::test]
    async fn a_revoked_or_missing_access_closes_its_streams_at_their_end() {
        let tunnels = Tunnels::new();
        let _gate = online(&tunnels);
        // The access the stream was opened under is gone by its end, by a path that did not
        // close the stream itself: whatever the grants now say, the stream does not outlive it.
        let mut stream = open(&tunnels, 9, StreamKind::Http, StreamEnds::new(10_000, Some(1_000)));
        assert_eq!(tunnels.expire_streams(None, 1_000).await, 1);
        let reason = closed(&mut stream).expect("the Hub closed the stream");
        assert_eq!((reason.code, reason.message.as_str()), (CloseCode::Revoked, CLOSE_ACCESS_EXPIRED));
    }
}
