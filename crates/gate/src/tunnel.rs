//! The tunnel client (protocol/page-tunnel-v0.md, "Connection" and "Streams"): one outbound
//! WebSocket to the Hub's `/tunnel`, the plugin Host's signed hello, the machine announcement,
//! the heartbeat, and the service of every stream the Hub opens against DSH on loopback. The
//! tunnel is reopened with backoff (1 s, doubling, capped at 30 s); every stream dies with it.
//! Two ends are terminal and never reconnect: the Hub closing the tunnel with 1008
//! `machine_revoked` (the machine was thrown out) or `machine_left` (the gate asked to leave).
//! A 1013 `store_unavailable` close (the Hub's account store did not answer) is the opposite:
//! try again later, with the same join ticket, which the Hub did not spend.
//!
//! The connection phase after tunnel-ready carries text frames of the codec's
//! `ConnectionMessage`: the Hub's `access-revoked` (an account lost its access to this
//! machine: logged, the tunnel stays) and `machine-confirmed` are logged; the gate's
//! `revoke-access` and `machine-leave` come from the control channel
//! ([`TunnelClient::with_control`]), which also keeps what was asked while the tunnel was down
//! and sends it first at the next tunnel-ready.
//!
//! Frames are the `page-tunnel` codec's; this module only dispatches them. Every stream runs
//! in its own task with an inbound channel the tunnel loop fills; the task sends its frames
//! through the tunnel's outbound channel, which the writer task alone puts on the socket.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use drc_client_core::client::Device;
use drc_client_core::hello_auth::HelloSigner;
use drc_client_core::identity::Identity;
use drc_protocol::Role;
use futures_util::{SinkExt, StreamExt};
use http::{Method, header};
use http_body::Frame as BodyFrame;
use http_body_util::{BodyExt, StreamBody};
use hyper::body::Incoming;
use page_tunnel::{CloseCode, CloseReason, ConnectionMessage, Credit, DEFAULT_INITIAL_CREDIT, Frame, Limits, OpenRequest, ResponseHead, StreamId, decode_with_limits, peek};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::headers::{downstream_response_headers, header_map, header_pairs, is_websocket_upgrade, upgrade_response_headers};
use crate::token::redact;
use crate::upstream::{Body, BoxError, RequestBody, Upstream, WsDialError};
use crate::proxy::websocket_config;

/// How long the Hub may take to answer the hello and the machine announcement.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// The reconnect backoff after a tunnel ends.
const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// Frames one stream task may have queued on the tunnel before it waits.
const STREAM_OUT_QUEUE: usize = 16;
/// Inbound frames the tunnel loop may queue on one stream before it waits (backpressure on
/// the whole tunnel rather than unbounded memory).
const STREAM_IN_QUEUE: usize = 4;

type TunnelSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// What the tunnel client needs to say hello and to serve streams.
pub struct TunnelConfig {
    /// The Hub's tunnel endpoint, `ws://<hub>/tunnel`.
    pub hub_url: String,
    /// The device as the plugin Host presents it (role `host`; the stored key signs the hello).
    pub device: Device,
    /// The capabilities the hello advertises; it must include [`CAPABILITY`].
    pub caps: Vec<String>,
    /// The free JSON of the machine announcement.
    pub capabilities: Value,
    /// The join ticket of a gate that was started with one: the hello then carries
    /// `{"join": {"ticket": <text>}}`, and the Hub either registers the device under the
    /// ticket's account or closes the tunnel with `bad_join_ticket`.
    pub join: Option<String>,
}

/// The start of the close reason with which the Hub refuses a join ticket.
pub const BAD_JOIN_TICKET: &str = "bad_join_ticket";
/// The start of the close reason with which the Hub throws the machine out (1008).
pub const MACHINE_REVOKED: &str = "machine_revoked";
/// The start of the close reason with which the Hub answers the gate's `machine-leave` (1008).
pub const MACHINE_LEFT: &str = "machine_left";
/// The close reason of a hello or a join the Hub could not decide because its account store
/// did not answer (1013, try again later; R4 of the 2026-12-04 flow review).
pub const STORE_UNAVAILABLE: &str = "store_unavailable";
/// The close code of [`STORE_UNAVAILABLE`] (RFC 6455 "Try Again Later").
pub const TRY_AGAIN_LATER: u16 = 1013;

/// Why the tunnel client stopped for good.
#[derive(Debug)]
pub enum TunnelStop {
    /// The Hub refused the join ticket (1008 `bad_join_ticket`): reconnecting cannot help.
    BadJoinTicket(String),
    /// The Hub threw the machine out (1008 `machine_revoked`): the caller forgets the pin and
    /// the device key; there is nothing to reconnect to.
    MachineRevoked(String),
    /// The gate asked to leave and the Hub agreed (1008 `machine_left`): the caller forgets the
    /// pin and the device key.
    MachineLeft(String),
    /// Any other end that is not the shutdown.
    Failed(String),
}

impl std::fmt::Display for TunnelStop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TunnelStop::BadJoinTicket(reason) => write!(f, "the Hub refused the join ticket: {reason}"),
            TunnelStop::MachineRevoked(reason) => write!(f, "the Hub revoked this machine: {reason}"),
            TunnelStop::MachineLeft(reason) => write!(f, "the machine left: {reason}"),
            TunnelStop::Failed(reason) => write!(f, "{reason}"),
        }
    }
}

/// Whether a url's authority (`host[:port]`, `[v6][:port]`) names this machine: `localhost`, an
/// address of 127.0.0.0/8 or `::1`. Only a Hub on this machine may be dialled without TLS
/// (2026-12-05): the tunnel gives the Hub control of this DSH, and the relayed pages carry the
/// browser's session.
pub fn is_loopback_authority(authority: &str) -> bool {
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or(rest, |(host, _)| host),
        None => authority.rsplit_once(':').map_or(authority, |(host, _)| host),
    };
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Why a plain-text (`http`, `ws`) url of a Hub on another machine is refused, if it is.
pub fn plain_text_refusal(what: &str, scheme: &str, authority: &str) -> Option<String> {
    if !matches!(scheme, "http" | "ws") || is_loopback_authority(authority) {
        return None;
    }
    Some(format!("{what} names the Hub at {authority} over {scheme}://: a Hub on another machine is reached over TLS only (https:// or wss://)"))
}

impl TunnelConfig {
    /// The tunnel url of a Hub url given with or without the `/tunnel` path.
    pub fn tunnel_url(hub: &str) -> Result<String, String> {
        let (scheme, rest) = hub.split_once("://").ok_or_else(|| format!("the Hub url {hub:?} has no scheme"))?;
        if !matches!(scheme, "ws" | "wss") {
            return Err(format!("the Hub url {hub:?} is not a ws:// or wss:// url"));
        }
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        if let Some(refusal) = plain_text_refusal("the Hub url", scheme, authority) {
            return Err(refusal);
        }
        let path = path.trim_end_matches('/');
        if !path.is_empty() && path != "tunnel" {
            return Err(format!("the Hub url {hub:?} must name the tunnel path or no path"));
        }
        Ok(format!("{scheme}://{authority}/tunnel"))
    }
}

/// The heartbeat and the limits of `tunnel-ready`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TunnelLimits {
    pub heartbeat: Duration,
    pub max_streams: u32,
    pub limits: Limits,
    /// The most bytes one WebSocket message may take, which the Hub announced in tunnel-ready;
    /// `None` for a Hub that predates the `data-more` pieces, which then must never receive one
    /// (the contract, 2026-12-07).
    pub max_message_bytes: Option<u32>,
}

impl Default for TunnelLimits {
    fn default() -> Self {
        TunnelLimits { heartbeat: Duration::from_millis(page_tunnel::DEFAULT_HEARTBEAT_MS as u64), max_streams: page_tunnel::DEFAULT_MAX_STREAMS, limits: Limits::DEFAULT, max_message_bytes: None }
    }
}

impl TunnelLimits {
    fn from_ready(message: ConnectionMessage) -> Result<Self, String> {
        match message {
            ConnectionMessage::TunnelReady { heartbeat_ms, max_streams, max_header_bytes, max_data_bytes, max_message_bytes } => {
                if heartbeat_ms == 0 || max_streams == 0 || max_header_bytes == 0 || max_data_bytes == 0 || max_message_bytes == Some(0) {
                    return Err("tunnel-ready carried a zero heartbeat or limit".to_owned());
                }
                Ok(TunnelLimits { heartbeat: Duration::from_millis(heartbeat_ms as u64), max_streams, limits: Limits::new(max_header_bytes, max_data_bytes), max_message_bytes })
            }
            ConnectionMessage::Machine { .. } | ConnectionMessage::MachineConfirmed { .. } | ConnectionMessage::MachineLeave | ConnectionMessage::AccessRevoked { .. } | ConnectionMessage::RevokeAccess { .. } => {
                Err("expected tunnel-ready and got another text frame of the connection phase".to_owned())
            },
        }
    }
}

/// The `room` member of the gate's hello: page-tunnel/0 and drc-protocol refuse a hello without
/// it, the Hub verifies the member inside the signature and reads it nowhere else, so every gate
/// sends this one value.
pub const HELLO_ROOM: &str = "Home";

/// The device of a stored identity as the plugin Host presents it: role `host`, the hello
/// signed with the identity's key, this crate's version as the plugin version.
pub fn device_from_identity(identity: &Identity, name: &str) -> Result<Device, String> {
    let signer = identity.signing_key().map_err(|e| format!("the device key is unusable: {e}"))?;
    Ok(Device {
        role: Role::Host,
        device_id: identity.device_id.clone(),
        name: name.to_owned(),
        room: HELLO_ROOM.to_owned(),
        dsh_version: None,
        plugin_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        hello_auth: Some(HelloSigner::new(signer)),
    })
}

/// The tunnel client over one upstream. `shutdown` ends the tunnel and every stream.
pub struct TunnelClient {
    cfg: TunnelConfig,
    upstream: Arc<Upstream>,
    shutdown: watch::Receiver<bool>,
    /// Text frames of the connection phase the caller wants on the wire (`revoke-access`,
    /// `machine-leave`): sent at once while the tunnel is up, and first at the next tunnel-ready
    /// for whatever came while it was down.
    control: Option<mpsc::UnboundedReceiver<String>>,
}

/// How one session ended.
enum SessionEnd {
    /// tunnel-ready was reached; the string says why the frame loop ended.
    Served(String),
    /// The Hub refused the join ticket.
    BadJoinTicket(String),
    /// The Hub threw the machine out: terminal.
    MachineRevoked(String),
    /// The Hub agreed to the gate's `machine-leave`: terminal.
    MachineLeft(String),
    /// Not ready; the client reconnects.
    Failed(String),
}

/// How the frame loop of a served session ended.
#[derive(Debug)]
enum LoopEnd {
    /// A close or an error the gate reconnects after.
    Ended(String),
    /// 1008 `machine_revoked`: terminal.
    Revoked(String),
    /// 1008 `machine_left`: terminal.
    Left(String),
}

/// The end of the frame loop as a session end.
fn loop_end(end: LoopEnd) -> SessionEnd {
    match end {
        LoopEnd::Ended(reason) => SessionEnd::Served(reason),
        LoopEnd::Revoked(reason) => SessionEnd::MachineRevoked(reason),
        LoopEnd::Left(reason) => SessionEnd::MachineLeft(reason),
    }
}

/// A handshake wait that ended without its frame.
enum HandshakeEnd {
    /// The Hub closed the tunnel (with a close frame, or without one).
    Closed(Option<CloseFrame>),
    TimedOut(Duration),
    Other(String),
}

impl std::fmt::Display for HandshakeEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HandshakeEnd::Closed(frame) => write!(f, "the Hub closed the tunnel: {}", close_text(frame.as_ref())),
            HandshakeEnd::TimedOut(limit) => write!(f, "the Hub did not answer within {} s", limit.as_secs()),
            HandshakeEnd::Other(reason) => write!(f, "{reason}"),
        }
    }
}

/// The end of a handshake wait as a session end: a refused join ticket and a revoked machine
/// are final; a store the Hub could not reach is a failure to reconnect from.
fn handshake_end(end: HandshakeEnd) -> SessionEnd {
    match &end {
        HandshakeEnd::Closed(frame) if is_store_unavailable(frame.as_ref()) => SessionEnd::Failed(format!("the Hub could not reach its account store; trying again ({})", close_text(frame.as_ref()))),
        HandshakeEnd::Closed(frame) if is_bad_join_ticket(frame.as_ref()) => SessionEnd::BadJoinTicket(close_text(frame.as_ref())),
        HandshakeEnd::Closed(frame) if is_machine_revoked(frame.as_ref()) => SessionEnd::MachineRevoked(close_text(frame.as_ref())),
        HandshakeEnd::Closed(frame) if is_machine_left(frame.as_ref()) => SessionEnd::MachineLeft(close_text(frame.as_ref())),
        _ => SessionEnd::Failed(end.to_string()),
    }
}

/// What the Hub said in a text frame of the connection phase (after tunnel-ready): logged,
/// and nothing else changes on this side.
fn note_hub_text(text: &str) {
    match serde_json::from_str::<ConnectionMessage>(text) {
        Ok(ConnectionMessage::AccessRevoked { account, name }) => {
            warn!("the Hub revoked the access of account {name} (id {account}) to this machine; its streams are closed, the tunnel stays");
        },
        Ok(ConnectionMessage::MachineConfirmed { grant_expires_at_ms }) => {
            let until = grant_expires_at_ms.map(|ms| ms.to_string()).unwrap_or_else(|| "never".to_owned());
            info!("the Hub confirmed the join; the account holds access until {until}");
        },
        Ok(_) => {},
        Err(_) => info!("a text frame of the Hub that is not the connection phase; ignored"),
    }
}

/// Whether a close frame is the Hub refusing a join ticket: 1008 and a reason that starts
/// with `bad_join_ticket`.
pub fn is_bad_join_ticket(frame: Option<&CloseFrame>) -> bool {
    closes_with(frame, BAD_JOIN_TICKET)
}

/// Whether a close frame is the Hub throwing the machine out: 1008 and a reason that starts
/// with `machine_revoked`.
pub fn is_machine_revoked(frame: Option<&CloseFrame>) -> bool {
    closes_with(frame, MACHINE_REVOKED)
}

/// Whether a close frame is the Hub agreeing to the gate's `machine-leave`: 1008 and a reason
/// that starts with `machine_left`.
pub fn is_machine_left(frame: Option<&CloseFrame>) -> bool {
    closes_with(frame, MACHINE_LEFT)
}

/// Whether a close frame is the Hub deferring a hello or a join because its account store did
/// not answer: 1013 and a reason that starts with `store_unavailable`. Not terminal.
pub fn is_store_unavailable(frame: Option<&CloseFrame>) -> bool {
    frame.is_some_and(|frame| u16::from(frame.code) == TRY_AGAIN_LATER && frame.reason.as_str().trim_start().starts_with(STORE_UNAVAILABLE))
}

fn closes_with(frame: Option<&CloseFrame>, start: &str) -> bool {
    match frame {
        Some(frame) => u16::from(frame.code) == 1008 && frame.reason.as_str().trim_start().starts_with(start),
        None => false,
    }
}

/// What the writer task puts on the tunnel socket.
enum Out {
    Frame(Frame),
    Text(String),
}

/// What the inbound pump of an HTTP stream tells the response phase.
#[derive(Debug)]
enum Event {
    Credit(u32),
    /// The Hub closed the stream; why does not change what the response phase does.
    Close,
}

/// What one stream task may use.
struct StreamCtx {
    upstream: Arc<Upstream>,
    out: mpsc::Sender<Out>,
    limits: Limits,
    /// The most bytes one WebSocket message may take, as the Hub announced it; `None` means the
    /// Hub predates the `data-more` pieces and must never receive one (the contract, 2026-12-07).
    max_message_bytes: Option<u32>,
}

impl StreamCtx {
    async fn send(&self, frame: Frame) -> bool {
        self.out.send(Out::Frame(frame)).await.is_ok()
    }

    async fn close(&self, stream: StreamId, code: CloseCode, message: impl Into<String>) {
        let _ = self.send(Frame::Close { stream, reason: CloseReason::new(code, message) }).await;
    }
}

impl TunnelClient {
    pub fn new(cfg: TunnelConfig, upstream: Arc<Upstream>, shutdown: watch::Receiver<bool>) -> Self {
        TunnelClient { cfg, upstream, shutdown, control: None }
    }

    /// Take text frames of the connection phase to put on the wire (`revoke-access`,
    /// `machine-leave`, already serialized): at once while the tunnel is up, else first at the
    /// next tunnel-ready.
    pub fn with_control(mut self, control: mpsc::UnboundedReceiver<String>) -> Self {
        self.control = Some(control);
        self
    }

    /// Connect and serve, reconnect with backoff, until `shutdown`; a refused join ticket, a
    /// revoked machine and an agreed leave end the client for good.
    pub async fn run(mut self) -> Result<(), TunnelStop> {
        let mut backoff = BACKOFF_START;
        loop {
            if *self.shutdown.borrow() {
                return Ok(());
            }
            match self.session().await {
                SessionEnd::Served(reason) => {
                    info!("tunnel ended: {reason}");
                    backoff = BACKOFF_START;
                }
                SessionEnd::Failed(reason) => warn!("tunnel: {reason}"),
                SessionEnd::BadJoinTicket(reason) => {
                    warn!("tunnel: the Hub refused the join ticket ({reason})");
                    return Err(TunnelStop::BadJoinTicket(reason));
                }
                SessionEnd::MachineRevoked(reason) => {
                    warn!("tunnel: the Hub revoked this machine ({reason}); not reconnecting");
                    return Err(TunnelStop::MachineRevoked(reason));
                }
                SessionEnd::MachineLeft(reason) => {
                    info!("tunnel: the Hub closed the tunnel after the leave ({reason}); not reconnecting");
                    return Err(TunnelStop::MachineLeft(reason));
                }
            }
            if *self.shutdown.borrow() {
                return Ok(());
            }
            info!("reconnecting the tunnel in {} ms", backoff.as_millis());
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = self.shutdown.changed() => return Ok(()),
            }
            backoff = (backoff * 2).min(BACKOFF_MAX);
        }
    }

    /// One connection: hello, welcome, machine, tunnel-ready, then the frame loop.
    async fn session(&mut self) -> SessionEnd {
        let request = match self.cfg.hub_url.as_str().into_client_request() {
            Ok(request) => request,
            Err(e) => return SessionEnd::Failed(format!("the Hub url is not a WebSocket url: {e}")),
        };
        let (socket, _response) = match connect_async_with_config(request, Some(websocket_config()), false).await {
            Ok(connected) => connected,
            Err(e) => return SessionEnd::Failed(format!("cannot reach the Hub: {}", redact(&e.to_string()))),
        };
        info!("connected to the Hub at {}", redact(&self.cfg.hub_url));
        let (sink, stream) = socket.split();
        let mut stream = stream;
        let mut sink = sink;

        // The hello of a plugin Host, signed with the stored device key, advertising the tunnel
        // capability; a gate started with a join ticket carries it next to the signed fields.
        let mut hello = self.cfg.device.hello_frame_advertising(&self.cfg.caps);
        if let Some(ticket) = &self.cfg.join {
            if let Some(object) = hello.as_object_mut() {
                object.insert("join".to_owned(), serde_json::json!({ "ticket": ticket }));
            }
        }
        if sink.send(Message::text(hello.to_string())).await.is_err() {
            return SessionEnd::Failed("the Hub closed the tunnel before the hello was sent".to_owned());
        }
        let welcome = match next_text(&mut stream, HANDSHAKE_TIMEOUT).await {
            Ok(welcome) => welcome,
            Err(end) => return handshake_end(end),
        };
        if welcome.get("t").and_then(Value::as_str) != Some("welcome") {
            return SessionEnd::Failed(format!("the Hub refused the hello: {}", welcome.get("code").and_then(Value::as_str).unwrap_or("no welcome")));
        }
        info!("welcomed by the Hub (conn {})", welcome.get("connId").and_then(Value::as_u64).map(|n| n.to_string()).unwrap_or_else(|| "?".to_owned()));
        let machine = ConnectionMessage::machine(self.cfg.device.device_id.clone(), self.cfg.device.name.clone(), self.cfg.capabilities.clone());
        if sink.send(Message::text(serde_json::to_string(&machine).expect("a machine announcement serializes"))).await.is_err() {
            return SessionEnd::Failed("the Hub closed the tunnel before the machine announcement was sent".to_owned());
        }
        // A text that is not of the connection phase is skipped here, a bounded number of times.
        let mut skipped = 0u32;
        let limits = loop {
            let ready = match next_text(&mut stream, HANDSHAKE_TIMEOUT).await {
                Ok(ready) => ready,
                Err(end) => return handshake_end(end),
            };
            match serde_json::from_value::<ConnectionMessage>(ready) {
                Ok(message) => break TunnelLimits::from_ready(message),
                Err(e) if skipped < 16 && e.to_string().starts_with("unknown variant") => {
                    skipped += 1;
                    info!("a text frame of the Hub that is not the connection phase, before tunnel-ready; ignored");
                }
                Err(e) => break Err(format!("the Hub's tunnel-ready is not the contract's shape: {e}")),
            }
        };
        let limits = match limits {
            Ok(limits) => limits,
            Err(e) => return SessionEnd::Failed(e),
        };
        let max_message = limits.max_message_bytes.map_or("unannounced: no data-more piece".to_owned(), |bytes| format!("{} bytes", bytes));
        info!("tunnel ready (heartbeat {} ms, at most {} streams, header {} bytes, data {} bytes, a WebSocket message at most {})", limits.heartbeat.as_millis(), limits.max_streams, limits.limits.max_header_bytes, limits.limits.max_data_bytes, max_message);
        loop_end(self.serve(sink, stream, limits).await)
    }

    /// The frame loop: one reader (the Hub's frames), one writer task (everyone's frames),
    /// the heartbeat, and the stream table.
    /// The frame loop of one served session. The control receiver is taken out of the client
    /// for the loop and put back afterwards: it must outlive a session, or a line asked while
    /// the tunnel is down would find the channel closed.
    async fn serve(&mut self, sink: futures_util::stream::SplitSink<TunnelSocket, Message>, stream: futures_util::stream::SplitStream<TunnelSocket>, limits: TunnelLimits) -> LoopEnd {
        let mut control = self.control.take();
        let end = self.serve_frames(sink, stream, limits, &mut control).await;
        self.control = control;
        end
    }

    async fn serve_frames(&self, sink: futures_util::stream::SplitSink<TunnelSocket, Message>, mut stream: futures_util::stream::SplitStream<TunnelSocket>, limits: TunnelLimits, control: &mut Option<mpsc::UnboundedReceiver<String>>) -> LoopEnd {
        let (out_tx, out_rx) = mpsc::channel::<Out>(STREAM_OUT_QUEUE * 4);
        let (done_tx, mut done_rx) = mpsc::unbounded_channel::<StreamId>();
        let writer = tokio::spawn(write_frames(sink, out_rx));
        let mut streams: HashMap<StreamId, mpsc::Sender<Frame>> = HashMap::new();
        let mut tasks = JoinSet::new();
        let mut heartbeat = tokio::time::interval(limits.heartbeat);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_pong = Instant::now();
        let mut shutdown = self.shutdown.clone();

        // What the control channel asked while the tunnel was down goes first.
        if let Some(control) = control.as_mut() {
            while let Ok(text) = control.try_recv() {
                if out_tx.send(Out::Text(text)).await.is_err() {
                    return LoopEnd::Ended("the tunnel writer stopped".to_owned());
                }
            }
        }

        let end = loop {
            tokio::select! {
                _ = shutdown.changed() => break LoopEnd::Ended("shutdown".to_owned()),
                text = async { match control.as_mut() { Some(control) => control.recv().await, None => std::future::pending().await } } => {
                    let Some(text) = text else { continue };
                    if out_tx.send(Out::Text(text)).await.is_err() {
                        break LoopEnd::Ended("the tunnel writer stopped".to_owned());
                    }
                }
                message = stream.next() => match message {
                    None => break LoopEnd::Ended("the Hub closed the tunnel".to_owned()),
                    Some(Err(e)) => break LoopEnd::Ended(format!("the tunnel socket failed: {}", redact(&e.to_string()))),
                    Some(Ok(Message::Close(frame))) => {
                        let text = close_text(frame.as_ref());
                        if is_machine_revoked(frame.as_ref()) {
                            break LoopEnd::Revoked(text);
                        }
                        if is_machine_left(frame.as_ref()) {
                            break LoopEnd::Left(text);
                        }
                        break LoopEnd::Ended(format!("the Hub closed the tunnel: {text}"));
                    },
                    // The connection phase after tunnel-ready (`access-revoked`, `machine-confirmed`),
                    // a text-level ping, or a text the gate does not act on: nothing here changes the stream table.
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(answer) = serde_json::from_str::<Value>(text.as_str())
                            && answer.get("t").and_then(Value::as_str) == Some("ping")
                        {
                            if out_tx.send(Out::Text(r#"{"t":"pong"}"#.to_owned())).await.is_err() {
                                break LoopEnd::Ended("the tunnel writer stopped".to_owned());
                            }
                        } else {
                            note_hub_text(text.as_str());
                        }
                    }
                    // WebSocket-level ping and pong: tungstenite answers pings itself.
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) | Some(Ok(Message::Frame(_))) => {}
                    Some(Ok(Message::Binary(bytes))) => match decode_with_limits(&bytes, &limits.limits) {
                        Ok(Frame::Ping) => {
                            if out_tx.send(Out::Frame(Frame::Pong)).await.is_err() {
                                break LoopEnd::Ended("the tunnel writer stopped".to_owned());
                            }
                        }
                        Ok(Frame::Pong) => last_pong = Instant::now(),
                        Ok(Frame::Head { .. }) => warn!("the Hub sent a head; only the gate sends heads"),
                        Ok(Frame::Open { stream: id, request }) => {
                            let ctx = StreamCtx { upstream: self.upstream.clone(), out: out_tx.clone(), limits: limits.limits, max_message_bytes: limits.max_message_bytes };
                            open_stream(id, request, ctx, &mut streams, done_tx.clone(), &mut tasks, limits.max_streams).await;
                        }
                        Ok(frame @ (Frame::Data { .. } | Frame::DataMore { .. } | Frame::End { .. } | Frame::Close { .. } | Frame::Credit { .. })) => {
                            let id = frame.stream().expect("a stream frame has a stream");
                            let inbound = streams.get(&id).cloned();
                            match inbound {
                                Some(inbound) => {
                                    if inbound.send(frame).await.is_err() {
                                        streams.remove(&id);
                                    }
                                }
                                None => info!("a frame for stream {id} that is gone; ignored"),
                            }
                        }
                        Err(refused) => {
                            // A frame over a limit names its stream (peek reads the header without judging
                            // the payload): that stream closes with limit; anything else is ignored.
                            let named = peek(&bytes).ok().and_then(|(_, _, id)| StreamId::new(id));
                            match (named, &refused) {
                                (Some(id), page_tunnel::DecodeError::Limit { ty, max, got }) => {
                                    warn!("stream {id}: a {ty} frame of {got} byte(s) over the limit of {max}; closing it");
                                    streams.remove(&id);
                                    let _ = out_tx.send(Out::Frame(Frame::Close { stream: id, reason: CloseReason::new(CloseCode::Limit, format!("{ty} frame of {got} byte(s) over the limit of {max}")) })).await;
                                }
                                _ => warn!("ignoring a frame the Hub sent that the codec refused: {refused}"),
                            }
                        }
                    },
                },
                Some(id) = done_rx.recv() => {
                    streams.remove(&id);
                }
                _ = heartbeat.tick() => {
                    if last_pong.elapsed() > limits.heartbeat * 2 {
                        break LoopEnd::Ended(format!("no pong from the Hub within two heartbeats ({} ms)", limits.heartbeat.as_millis() * 2));
                    }
                    if out_tx.send(Out::Frame(Frame::Ping)).await.is_err() {
                        break LoopEnd::Ended("the tunnel writer stopped".to_owned());
                    }
                }
            }
        };
        // Every stream dies with the tunnel: the tasks are dropped with their upstream
        // requests and sockets, and the inbound senders with them.
        tasks.abort_all();
        streams.clear();
        drop(out_tx);
        writer.abort();
        end
    }
}

/// Register a stream the Hub opened and start serving it.
async fn open_stream(
    id: StreamId,
    request: OpenRequest,
    ctx: StreamCtx,
    streams: &mut HashMap<StreamId, mpsc::Sender<Frame>>,
    done: mpsc::UnboundedSender<StreamId>,
    tasks: &mut JoinSet<()>,
    max_streams: u32,
) {
    if streams.contains_key(&id) {
        warn!("the Hub opened stream {id} twice; the second open is ignored");
        return;
    }
    if streams.len() >= max_streams as usize {
        warn!("stream {id}: over maxStreams {max_streams}; closing it");
        let _ = ctx.send(Frame::Close { stream: id, reason: CloseReason::new(CloseCode::Limit, format!("over maxStreams {max_streams}")) }).await;
        return;
    }
    let (inbound, inbound_rx) = mpsc::channel::<Frame>(STREAM_IN_QUEUE);
    streams.insert(id, inbound);
    tasks.spawn(async move {
        serve_stream(ctx, id, request, inbound_rx).await;
        let _ = done.send(id);
    });
}

/// One stream: a WebSocket upgrade, or an HTTP request whose body arrives as `data` frames.
async fn serve_stream(ctx: StreamCtx, id: StreamId, request: OpenRequest, inbound: mpsc::Receiver<Frame>) {
    let headers = header_map(&request.headers);
    if is_websocket_upgrade(&headers) || page_tunnel::header_values(&request.headers, "upgrade").any(|value| value.split(',').any(|token| token.trim().eq_ignore_ascii_case("websocket"))) {
        serve_websocket_stream(&ctx, id, &request.path, &headers, inbound).await;
        return;
    }
    let path = request.path;
    let Ok(method) = Method::from_bytes(request.method.as_bytes()) else {
        ctx.close(id, CloseCode::Limit, "the method is not an HTTP token").await;
        return;
    };
    if !path.starts_with('/') || path.starts_with("//") {
        ctx.close(id, CloseCode::Limit, "the path must be absolute-form-less (a path and query)").await;
        return;
    }
    // The request body: data frames until end, granted back as it is consumed. The pump is the
    // one reader of the inbound channel during the request phase and keeps reading credit and
    // close frames for the response phase.
    let (body_tx, body_rx) = mpsc::channel::<Bytes>(STREAM_IN_QUEUE);
    let (events_tx, events_rx) = mpsc::unbounded_channel::<Event>();
    let cancel = Arc::new(AtomicBool::new(false));
    tokio::spawn(pump_request_body(id, inbound, body_tx, events_tx, ctx.out.clone(), cancel.clone()));
    let body = request_body(body_rx, cancel.clone());
    let sent = ctx.upstream.send(&method, &path, &headers, RequestBody::Stream(body)).await;
    if cancel.load(Ordering::SeqCst) {
        // The Hub closed the stream while the request was in flight: the aborted request
        // surfaces as a client error here, and the Hub already knows.
        info!("stream {id} ended before DSH answered");
        return;
    }
    match sent {
        Ok(response) => relay_response(&ctx, id, response, events_rx).await,
        Err(e) => ctx.close(id, CloseCode::UpstreamError, redact(&e.to_string())).await,
    }
}

/// Read the inbound channel for the whole life of an HTTP stream: body bytes go to the
/// request body until `end`, the window is granted back as bytes are consumed, credit for
/// the response is passed on, and a close cancels the body and ends the stream. The pump ends
/// with the stream (the serve loop drops the sender once the stream task is done).
async fn pump_request_body(
    id: StreamId,
    mut inbound: mpsc::Receiver<Frame>,
    body: mpsc::Sender<Bytes>,
    events: mpsc::UnboundedSender<Event>,
    out: mpsc::Sender<Out>,
    cancel: Arc<AtomicBool>,
) {
    let mut window = Credit::new(DEFAULT_INITIAL_CREDIT);
    let mut body = Some(body);
    while let Some(frame) = inbound.recv().await {
        match frame {
            // The Hub never sends data-more on an HTTP stream; a receiver treats one as data (a body
            // has no message boundary).
            Frame::Data { payload, .. } | Frame::DataMore { payload, .. } => {
                // Consume after the forward: a slow DSH stalls the window instead of memory.
                // Data after `end` violates the contract; it is counted and dropped so the
                // Hub's window still completes.
                if let Some(body) = body.as_ref() {
                    let _gone = body.send(payload.clone()).await.is_err();
                }
                if window.consume(payload.len() as u64).is_ok() && let Some(grant) = window.take_grant() {
                    _ = out.send(Out::Frame(Frame::Credit { stream: id, bytes: grant })).await;
                }
            }
            Frame::End { .. } => {
                // Dropping the sender ends the request body; the buffered bytes still go out.
                drop(body.take());
            }
            Frame::Close { reason, .. } => {
                info!("stream {id} closed by the Hub: {} ({})", reason.message, reason.code.as_str());
                cancel.store(true, Ordering::SeqCst);
                let _ = events.send(Event::Close);
                break;
            }
            Frame::Credit { bytes, .. } => {
                let _ = events.send(Event::Credit(bytes));
            }
            _ => {}
        }
    }
}


/// The request body as an HTTP body: the pump's bytes until it drops the sender; an error
/// once the Hub closed the stream, so the request to DSH is aborted rather than shortened.
fn request_body(bytes: mpsc::Receiver<Bytes>, cancel: Arc<AtomicBool>) -> Body {
    let stream = futures_util::stream::unfold(Some(bytes), move |bytes| {
        let cancel = cancel.clone();
        async move {
            let mut bytes = bytes?;
            match bytes.recv().await {
                Some(next) => {
                    if cancel.load(Ordering::SeqCst) {
                        return Some((Err(cancelled()), None));
                    }
                    Some((Ok(BodyFrame::data(next)), Some(bytes)))
                }
                None => {
                    None
                }
            }
        }
    });
    BodyExt::boxed(StreamBody::new(stream))
}

fn cancelled() -> BoxError {
    BoxError::from("the stream was closed before the request body was complete")
}

/// The response phase: head, then data frames within the credit the Hub grants, then end; a
/// close from the Hub or an upstream error ends it.
async fn relay_response(ctx: &StreamCtx, id: StreamId, response: http::Response<Incoming>, mut events: mpsc::UnboundedReceiver<Event>) {
    let (parts, mut body) = response.into_parts();
    let mut headers = downstream_response_headers(&parts.headers);
    // The Hub keeps content-length when present and streams exactly that many bytes.
    if let Some(len) = parts.headers.get(header::CONTENT_LENGTH) {
        headers.insert(header::CONTENT_LENGTH, len.clone());
    }
    let head = ResponseHead { status: parts.status.as_u16(), headers: header_pairs(&headers) };
    if !ctx.send(Frame::Head { stream: id, head }).await {
        return;
    }
    let mut window = Credit::new(DEFAULT_INITIAL_CREDIT);
    loop {
        tokio::select! {
            frame = body.frame() => match frame {
                Some(Ok(frame)) => {
                    let Ok(payload) = frame.into_data() else { continue };
                    let mut rest = payload;
                    while !rest.is_empty() {
                        // Wait for credit before the next piece; the Hub grants as the browser consumes.
                        if window.available() == 0 && !wait_for_credit(&mut events, &mut window).await {
                            return;
                        }
                        let take = rest.len().min(ctx.limits.max_data_bytes as usize).min(window.available() as usize);
                        if window.consume(take as u64).is_err() {
                            return;
                        }
                        let piece = rest.slice(..take);
                        rest = rest.slice(take..);
                        if !ctx.send(Frame::Data { stream: id, text: false, payload: piece }).await {
                            return;
                        }
                    }
                }
                // An upstream error after the head: the stream closes; nothing more is written over it.
                Some(Err(e)) => {
                    warn!("stream {id}: DSH failed mid-body: {}", redact(&e.to_string()));
                    ctx.close(id, CloseCode::UpstreamError, redact(&e.to_string())).await;
                    return;
                }
                None => {
                    let _ = ctx.send(Frame::End { stream: id }).await;
                    return;
                }
            },
            event = events.recv() => match event {
                Some(Event::Credit(bytes)) => {
                    let _ = window.grant(bytes);
                }
                Some(Event::Close) | None => return,
            },
        }
    }
}

/// Block until the window has credit again; false when the Hub closed the stream.
async fn wait_for_credit(events: &mut mpsc::UnboundedReceiver<Event>, window: &mut Credit) -> bool {
    while window.available() == 0 {
        match events.recv().await {
            Some(Event::Credit(bytes)) => {
                let _ = window.grant(bytes);
            }
            Some(Event::Close) | None => return false,
        }
    }
    true
}

/// A WebSocket upgrade stream: head 101, then every WebSocket message is one data frame each
/// way; close ends it in both directions.
async fn serve_websocket_stream(ctx: &StreamCtx, id: StreamId, path: &str, headers: &http::HeaderMap, inbound: mpsc::Receiver<Frame>) {
    let upstream = match ctx.upstream.websocket(path, headers).await {
        Ok(upstream) => upstream,
        Err(WsDialError::Refused(refused)) => {
            // DSH refused the upgrade (401, 403): its answer is the stream's answer.
            let (parts, _) = refused.into_parts();
            let _ = ctx.send(Frame::Head { stream: id, head: ResponseHead { status: parts.status.as_u16(), headers: header_pairs(&downstream_response_headers(&parts.headers)) } }).await;
            let _ = ctx.send(Frame::End { stream: id }).await;
            return;
        }
        Err(e) => {
            ctx.close(id, CloseCode::UpstreamError, e.to_string()).await;
            return;
        }
    };
    let head = ResponseHead { status: 101, headers: header_pairs(&upgrade_response_headers(upstream.response.headers())) };
    if !ctx.send(Frame::Head { stream: id, head }).await {
        return;
    }
    relay_websocket(ctx, id, upstream.stream, inbound).await;
}

/// How the relay of a WebSocket stream ended.
#[derive(Debug)]
enum Outcome {
    /// DSH closed its socket (its code and reason travel in the message).
    DshClosed(String),
    /// DSH's socket failed.
    DshFailed(String),
    /// The browser side sent `end`: a WebSocket has no half-close, so both sides close.
    BrowserFinished,
    /// The Hub closed the stream; it already knows.
    HubClosed,
    /// A text frame from the browser was not UTF-8.
    BadText,
    /// A WebSocket message from DSH is over what one message may take on this tunnel: the
    /// announced `maxMessageBytes`, or one data frame against a Hub that announced none.
    MessageTooLarge(usize),
    /// The tunnel or DSH's socket is gone; nobody is left to tell.
    Gone(&'static str),
}

impl Outcome {
    fn close_reason(&self) -> Option<(CloseCode, String)> {
        match self {
            Outcome::DshClosed(reason) => Some((CloseCode::Aborted, reason.clone())),
            Outcome::DshFailed(reason) => Some((CloseCode::UpstreamError, reason.clone())),
            Outcome::BrowserFinished => Some((CloseCode::Aborted, "the browser side finished".to_owned())),
            Outcome::BadText => Some((CloseCode::Aborted, "a text frame from the browser was not UTF-8".to_owned())),
            Outcome::MessageTooLarge(limit) => Some((CloseCode::Limit, format!("a WebSocket message over {limit} bytes"))),
            Outcome::HubClosed | Outcome::Gone(_) => None,
        }
    }
}

/// Relay a WebSocket stream: DSH's messages go out as data frames within the credit the Hub
/// grants, the browser's frames go to DSH with the window granted back as they are forwarded;
/// every ending closes the stream once (to the Hub, to DSH, or both).
async fn relay_websocket(ctx: &StreamCtx, id: StreamId, upstream: crate::upstream::DshWebSocket, mut inbound: mpsc::Receiver<Frame>) {
    let (mut to_dsh, mut from_dsh) = upstream.split();
    // The gate's window towards the Hub, and the window the Hub has towards the gate.
    let mut window = Credit::new(DEFAULT_INITIAL_CREDIT);
    let mut inbound_window = Credit::new(DEFAULT_INITIAL_CREDIT);
    let mut pending: Option<(Bytes, bool)> = None;
    // A message larger than one frame travels as data-more pieces closed by one data frame, but
    // only to a Hub that announced maxMessageBytes: an older Hub closes the whole tunnel on the
    // unknown type. With no announcement a message is never split; it waits for enough credit to
    // go as one frame (the contract, 2026-12-07).
    let max_message = ctx.max_message_bytes.map_or(ctx.limits.max_data_bytes as usize, |bytes| bytes as usize);
    let outcome = 'end: loop {
        // A message from DSH goes out within the credit the Hub granted.
        if let Some((payload, text)) = pending.take() {
            if payload.len() > max_message {
                break Outcome::MessageTooLarge(max_message);
            }
            // The frame that ends the message takes all that is left, so it goes out only when the
            // credit covers it. Otherwise a piece goes out of what the credit allows, and the gate
            // waits only at zero credit: the Hub grants credit when it receives a frame and the
            // window is at half or below, so a gate that waits for credit above zero with nothing
            // sent waits for nothing. Without an announced cap nothing is split, and a message the
            // credit does not cover now is refused with `limit`: it could never be sent whole.
            let splittable = ctx.max_message_bytes.is_some();
            let last;
            loop {
                let left = payload.len() as u64;
                let whole_frame = left <= ctx.limits.max_data_bytes as u64;
                let covered = window.available() >= left;
                if covered {
                    last = whole_frame;
                    break;
                }
                if !splittable {
                    warn!("websocket stream {id}: a message of {left} bytes is over the credit left ({}) and the Hub takes no pieces", window.available());
                    break 'end Outcome::MessageTooLarge(max_message);
                }
                if window.available() > 0 {
                    last = false;
                    break;
                }
                match inbound.recv().await {
                    Some(Frame::Credit { bytes, .. }) => {
                        let _ = window.grant(bytes);
                    }
                    Some(frame) => match inbound_to_dsh(&ctx, id, frame, &mut to_dsh, &mut inbound_window).await {
                        Flow::Continue => {}
                        Flow::End(outcome) => break 'end outcome,
                    },
                    None => break 'end Outcome::Gone("the tunnel is gone"),
                }
            }
            // A piece that is not the whole message leaves at least one byte for the final data
            // frame, which gives the message its kind.
            let take = if last { payload.len() } else { (payload.len() - 1).min(ctx.limits.max_data_bytes as usize).min(window.available() as usize) };
            if window.consume(take as u64).is_err() {
                break Outcome::Gone("credit underflow");
            }
            let piece = payload.slice(..take);
            let tail = payload.slice(take..);
            let frame = if tail.is_empty() { Frame::Data { stream: id, text, payload: piece } } else { Frame::DataMore { stream: id, payload: piece } };
            if !ctx.send(frame).await {
                break Outcome::Gone("the tunnel is gone");
            }
            if !tail.is_empty() {
                pending = Some((tail, text));
            }
            continue;
        }
        tokio::select! {
            message = from_dsh.next() => match message {
                Some(Ok(Message::Text(text))) => pending = Some((Bytes::copy_from_slice(text.as_bytes()), true)),
                Some(Ok(Message::Binary(payload))) => pending = Some((payload, false)),
                Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) | Some(Ok(Message::Frame(_))) => {}
                Some(Ok(Message::Close(frame))) => break Outcome::DshClosed(format!("DSH closed the WebSocket: {}", close_text(frame.as_ref()))),
                Some(Err(e)) => break Outcome::DshFailed(format!("the DSH WebSocket failed: {}", redact(&e.to_string()))),
                None => break Outcome::DshClosed("DSH closed the WebSocket".to_owned()),
            },
            frame = inbound.recv() => match frame {
                Some(frame) => match inbound_to_dsh(&ctx, id, frame, &mut to_dsh, &mut inbound_window).await {
                    Flow::Continue => {}
                    Flow::End(outcome) => break outcome,
                },
                None => break Outcome::Gone("the tunnel is gone"),
            },
        }
    };
    // DSH's side closes in every case (a close handshake when the socket is still there).
    let _ = to_dsh.close().await;
    match outcome.close_reason() {
        Some((code, reason)) => {
            info!("websocket stream {id} ended: {reason}");
            ctx.close(id, code, reason).await;
        }
        None => match outcome {
            Outcome::Gone(reason) => info!("websocket stream {id} ended: {reason}"),
            other => info!("websocket stream {id} ended: {other:?}"),
        },
    }
}

/// Whether an inbound frame of a WebSocket stream keeps the relay going.
enum Flow {
    Continue,
    End(Outcome),
}

/// One frame of the browser side on its way to DSH, with the window granted back as bytes
/// are forwarded.
async fn inbound_to_dsh(ctx: &StreamCtx, id: StreamId, frame: Frame, to_dsh: &mut futures_util::stream::SplitSink<crate::upstream::DshWebSocket, Message>, inbound_window: &mut Credit) -> Flow {
    match frame {
        // The Hub never sends data-more; a receiver treats one as data (it has no text bit).
        Frame::DataMore { payload, .. } | Frame::Data { payload, text: false, .. } => {
            if to_dsh.send(Message::Binary(payload.clone())).await.is_err() {
                return Flow::End(Outcome::Gone("the DSH WebSocket is gone"));
            }
            if inbound_window.consume(payload.len() as u64).is_ok() && let Some(grant) = inbound_window.take_grant() {
                let _ = ctx.send(Frame::Credit { stream: id, bytes: grant }).await;
            }
            Flow::Continue
        }
        Frame::Data { payload, text: true, .. } => {
            let message = {
                match std::str::from_utf8(&payload) {
                    Ok(text) => Message::text(text.to_owned()),
                    Err(_) => return Flow::End(Outcome::BadText),
                }
            };
            if to_dsh.send(message).await.is_err() {
                return Flow::End(Outcome::Gone("the DSH WebSocket is gone"));
            }
            if inbound_window.consume(payload.len() as u64).is_ok() && let Some(grant) = inbound_window.take_grant() {
                let _ = ctx.send(Frame::Credit { stream: id, bytes: grant }).await;
            }
            Flow::Continue
        }
        // A WebSocket has no half-close: the browser finished, so DSH's side closes.
        Frame::End { .. } => Flow::End(Outcome::BrowserFinished),
        Frame::Close { reason, .. } => {
            info!("stream {id} closed by the Hub: {} ({})", reason.message, reason.code.as_str());
            Flow::End(Outcome::HubClosed)
        }
        Frame::Credit { .. } => Flow::Continue,
        frame => {
            warn!("stream {id}: the Hub sent a {} on a WebSocket stream; ignored", frame.ty());
            Flow::Continue
        }
    }
}

/// The writer task: the only writer on the tunnel socket.
async fn write_frames(mut sink: futures_util::stream::SplitSink<TunnelSocket, Message>, mut out: mpsc::Receiver<Out>) {
    while let Some(out) = out.recv().await {
        let message = match out {
            Out::Frame(frame) => Message::Binary(page_tunnel::encode(&frame)),
            Out::Text(text) => Message::text(text),
        };
        if sink.send(message).await.is_err() {
            break;
        }
    }
    let _ = sink.close().await;
}

/// The next text frame of the Hub, within `limit`; a close, a timeout or an error ends the
/// wait, and a close keeps its frame so a refused join ticket can be told apart.
async fn next_text(stream: &mut futures_util::stream::SplitStream<TunnelSocket>, limit: Duration) -> Result<Value, HandshakeEnd> {
    let outcome = tokio::time::timeout(limit, async {
        loop {
            match stream.next().await {
                Some(Ok(Message::Text(text))) => {
                    return match serde_json::from_str::<Value>(text.as_str()) {
                        Ok(value) => Ok(value),
                        Err(e) => Err(HandshakeEnd::Other(format!("the Hub sent text that is not JSON: {e}"))),
                    };
                }
                Some(Ok(Message::Close(frame))) => return Err(HandshakeEnd::Closed(frame)),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(HandshakeEnd::Other(format!("the tunnel socket failed: {}", redact(&e.to_string())))),
                None => return Err(HandshakeEnd::Closed(None)),
            }
        }
    })
    .await;
    outcome.unwrap_or(Err(HandshakeEnd::TimedOut(limit)))
}

fn close_text(frame: Option<&CloseFrame>) -> String {
    frame.map(|frame| format!("{} ({})", frame.reason, u16::from(frame.code))).unwrap_or_else(|| "no reason".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hub_on_another_machine_is_dialled_over_tls_only() {
        assert_eq!(TunnelConfig::tunnel_url("wss://hub.example").as_deref(), Ok("wss://hub.example/tunnel"));
        assert_eq!(TunnelConfig::tunnel_url("wss://hub.example:8443/tunnel/").as_deref(), Ok("wss://hub.example:8443/tunnel"));
        for local in ["ws://127.0.0.1:50590", "ws://localhost:50590/tunnel", "ws://[::1]:50590", "ws://127.8.0.1"] {
            assert_eq!(TunnelConfig::tunnel_url(local), Ok(format!("{}/tunnel", local.trim_end_matches("/tunnel"))), "{local}");
        }
        for remote in ["ws://hub.example", "ws://hub.example:80/tunnel", "ws://192.168.1.20:50590", "ws://[2001:db8::1]:50590", "ws://localhost.example"] {
            let error = TunnelConfig::tunnel_url(remote).expect_err(remote);
            assert!(error.contains("TLS"), "{remote}: {error}");
        }
    }
}
