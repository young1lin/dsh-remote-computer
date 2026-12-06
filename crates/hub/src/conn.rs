//! The hello handshake and the admission of one Hub connection: the credential check, the Hub's
//! pin and replay rules, the device allowlist and the heartbeat bookkeeping. A connection here
//! is a machine's gate; a hello that names an account session is refused in every mode (the
//! account sessions of a plugin or a command line, and the devices they bound, left on
//! 2026-12-05: `docs/implement/hub-admin-2026-12-05.md`).
//!
//! [`Session`] holds the handshake state and is independent of the socket, so it is unit-tested
//! without I/O; the tunnel connection task ([`crate::tunnel::socket`]) drives it through
//! [`on_text_frame`] until the hello is admitted, then speaks page-tunnel/0 on its own. Any
//! other frame type is `no_hello` before the hello (the connection closes) and `bad_message`
//! after it.

#[cfg(test)]
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use serde_json::Value;
use tokio::time;

use crate::{
    auth::Credential,
    hub::{Admission, Hub, JoinRequest, Outbound, Principal, CLOSE_ADMISSION, CLOSE_KEY_CHANGED, CLOSE_STORE_UNAVAILABLE},
    log_info, log_warn,
    proto::{
        self, ConnId, HubError, T_HELLO, T_PING, T_PONG,
    },
    store::StoreError,
    allowlist,
};

/// Closed mode refuses a hello that proves no principal with this text.
pub const ADMISSION_REFUSED: &str = "this Hub admits allowlisted devices only";
/// A hello whose credential carries an account session (`hello.auth.session`), in every mode:
/// the Hub signs accounts in on the web only.
pub const SESSION_HELLO_REFUSED: &str = "this Hub signs accounts in on the web only: a hello carries no account session (hello.auth.session)";

/// Upper bound on the closing handshake before the socket is dropped.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Heartbeat parameters; the defaults are the protocol values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnConfig {
    pub ping_interval: Duration,
    pub max_missed_pongs: u32,
}

impl Default for ConnConfig {
    fn default() -> Self {
        ConnConfig {
            ping_interval: Duration::from_secs(20),
            max_missed_pongs: 2,
        }
    }
}

/// Heartbeat bookkeeping: one tick per ping interval; a client that misses
/// `max_missed` pongs in a row is dropped.
#[derive(Debug)]
pub struct Heartbeat {
    missed: u32,
    max_missed: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum HeartbeatAction {
    Ping,
    Drop,
}

impl Heartbeat {
    pub fn new(max_missed: u32) -> Self {
        Heartbeat { missed: 0, max_missed }
    }

    pub fn tick(&mut self) -> HeartbeatAction {
        if self.missed >= self.max_missed {
            return HeartbeatAction::Drop;
        }
        self.missed += 1;
        HeartbeatAction::Ping
    }

    pub fn on_pong(&mut self) {
        self.missed = 0;
    }
}

/// What the connection task must do after [`Session::on_frame`].
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// Frame to write back to the peer.
    pub reply: Option<Value>,
    /// Close the connection after writing `reply`; the value is the close reason.
    pub close: Option<&'static str>,
}

impl Outcome {
    fn reply(frame: Value) -> Self {
        Outcome { reply: Some(frame), ..Outcome::default() }
    }

    fn none() -> Self {
        Outcome::default()
    }

    fn close(frame: Value, reason: &'static str) -> Self {
        Outcome { reply: Some(frame), close: Some(reason), ..Outcome::default() }
    }
}

/// Handshake state and frame rules of one connection.
pub struct Session {
    conn_id: ConnId,
    /// Outbound queue shared with the Hub once hello is accepted.
    out: Option<Outbound>,
    /// Set once the Hub registered the hello.
    joined: bool,
    pub heartbeat: Heartbeat,
    /// A hello that passed the credential check and waits for [`admit`].
    pending: Option<PendingHello>,
}

/// A hello that passed the credential check and waits for admission. Resolving its proof
/// needs the store, which is async, so the connection task hands it over; it is never listed
/// or pinned before [`admit`] decides.
#[derive(Debug)]
pub struct PendingHello {
    hello: proto::Hello,
    credential: Option<Credential>,
}

/// A hello the Hub could not decide because the account store did not answer: no error frame,
/// the close [`CLOSE_STORE_UNAVAILABLE`] alone (1013 on `/tunnel`), so the gate tries again
/// later instead of taking a refusal for good (R4 of the 2026-12-04 flow review). The store's
/// error stays in the Hub's log; the peer learns nothing of it.
fn store_unavailable(conn_id: ConnId, hello: &proto::Hello, error: StoreError) -> Outcome {
    log_warn!("hello deferred conn={conn_id} device={} reason={CLOSE_STORE_UNAVAILABLE} error=\"{error}\"", hello.device_id);
    Outcome { reply: None, close: Some(CLOSE_STORE_UNAVAILABLE) }
}

/// The refusal of a hello that proved no principal: `unauthorized`, then 1008 `close`.
fn admission_refusal(conn_id: ConnId, hello: &proto::Hello, message: String, close: &'static str) -> Outcome {
    log_warn!("hello refused conn={conn_id} device={} code=unauthorized reason={close}", hello.device_id);
    Outcome::close(HubError::unauthorized(message).to_frame(), close)
}

impl Session {
    pub fn new(conn_id: ConnId, out: Outbound, cfg: ConnConfig) -> Self {
        Session { conn_id, out: Some(out), joined: false, heartbeat: Heartbeat::new(cfg.max_missed_pongs), pending: None }
    }

    /// The hello waiting for admission, if any ([`admit`] takes it).
    pub fn take_pending(&mut self) -> Option<PendingHello> {
        self.pending.take()
    }

    /// Encode a reply as one text frame (the Hub's connections are JSON).
    pub fn encode(&self, frame: Value) -> Message {
        text(frame)
    }

    pub fn conn_id(&self) -> ConnId {
        self.conn_id
    }

    pub fn is_joined(&self) -> bool {
        self.joined
    }

    /// Apply one inbound text frame. Malformed or unknown frames answer `bad_message`
    /// and keep the connection; any business frame before hello answers `no_hello` and
    /// closes it (rule 1). Heartbeat frames are accepted at any time.
    pub fn on_frame(&mut self, hub: &Hub, text: &str) -> Outcome {
        let frame = match proto::parse_frame(text) {
            Ok(frame) => frame,
            Err(e) => return self.reject("", e),
        };
        let t = proto::frame_type(&frame).unwrap_or_default().to_owned();
        self.on_value(hub, &t, frame)
    }

    /// Dispatch a parsed frame: the heartbeat at any time, the hello once, and nothing else.
    fn on_value(&mut self, hub: &Hub, t: &str, frame: Value) -> Outcome {
        match t {
            T_PING => Outcome::reply(proto::pong_frame()),
            T_PONG => {
                self.heartbeat.on_pong();
                Outcome::none()
            }
            T_HELLO => self.on_hello(hub, &frame),
            // Rule 1: no frame before the hello; the connection is closed. After it, an unknown type
            // is a `bad_message` reply to the sender and the connection stays.
            _ if !self.joined => {
                log_warn!("reject conn={} type={t} code=no_hello (closing)", self.conn_id);
                Outcome::close(HubError::no_hello().to_frame(), "no_hello")
            }
            _ => {
                let shown: String = t.chars().take(32).collect();
                self.reject("", HubError::bad_message(format!("unknown frame type {shown:?}")))
            }
        }
    }

    fn on_hello(&mut self, hub: &Hub, frame: &Value) -> Outcome {
        let conn_id = self.conn_id;
        if self.joined {
            return self.reject(T_HELLO, HubError::already_hello());
        }
        if self.pending.is_some() {
            return self.reject(T_HELLO, HubError::bad_message("a hello of this connection is already waiting for admission"));
        }
        let hello = match proto::parse_hello(frame) {
            Ok(hello) => hello,
            Err(e) => return self.reject(T_HELLO, e),
        };
        // A hello with a credential verifies before anything is pinned or replaced: the
        // timestamp window, then the Ed25519 signature over the canonical statement. A refusal is
        // `unauthorized` and closes with 1008; a malformed `auth` object was a `bad_message`
        // above and leaves the connection open, as every malformed frame does.
        let credential = match hello.auth.as_ref() {
            None => None,
            Some(auth) => match crate::auth::verify(&hello, auth, hub.now_ms()) {
                Ok(credential) => Some(credential),
                Err(refusal) => {
                    log_warn!("hello refused conn={conn_id} device={} code=unauthorized reason={}", hello.device_id, refusal.close_reason());
                    return Outcome::close(HubError::unauthorized(refusal.message()).to_frame(), refusal.close_reason());
                }
            },
        };
        // An account session in the credential is refused in every mode, before anything is
        // pinned: the session tokens of a plugin or a command line left on 2026-12-05, and a
        // web cookie is never a gate's to present.
        if credential.as_ref().is_some_and(|c| c.session.is_some()) {
            return admission_refusal(conn_id, &hello, SESSION_HELLO_REFUSED.to_owned(), CLOSE_ADMISSION);
        }
        // Admission is decided before anything is pinned or listed. The allowlist is read from
        // the store, which is async, so the hello is handed to [`admit`]; without a store
        // nothing can be proved, so closed mode refuses at once.
        let closed = hub.admission() == Admission::Closed;
        if closed && hub.store().pool().is_none() {
            return admission_refusal(conn_id, &hello, ADMISSION_REFUSED.to_owned(), CLOSE_ADMISSION);
        }
        if closed {
            self.pending = Some(PendingHello { hello, credential });
            return Outcome::none();
        }
        self.join(hub, hello, credential, None)
    }

    /// Register an admitted (or open-mode) hello: the join rules and the welcome.
    fn join(&mut self, hub: &Hub, hello: proto::Hello, credential: Option<Credential>, principal: Option<Principal>) -> Outcome {
        let conn_id = self.conn_id;
        let out = self.out.take().expect("out is taken exactly once, guarded by `joined` and `pending`");
        let auth = credential.is_some();
        let caps_len = hello.caps.len();
        // Kept for a refusal: the queue goes back to the session, unchanged, so a refused hello
        // leaves the session exactly as a never-said-hello one (the connection then closes).
        let spare = out.clone();
        let welcome = match hub.join(JoinRequest { conn_id, role: hello.role, device_id: hello.device_id.clone(), name: hello.name.clone(), out, credential, principal: principal.clone() }) {
            Ok(welcome) => welcome,
            Err(refused) => {
                // The table refused the credential (a changed key, a replayed nonce): the
                // error frame precedes the 1008 close.
                log_warn!("hello refused conn={conn_id} device={} code={} reason={}", hello.device_id, refused.error.code.as_str(), refused.close.unwrap_or("<none>"));
                self.out = Some(spare);
                return Outcome::close(refused.error.to_frame(), refused.close.unwrap_or("hello refused"));
            }
        };
        let admitted = match &principal {
            Some(Principal::Device) => "device",
            None => "none",
        };
        log_info!(
            "hello conn={conn_id} role={} device={} auth={auth} admitted={admitted} caps={}",
            hello.role.as_str(),
            hello.device_id,
            caps_len
        );
        self.joined = true;
        Outcome::reply(welcome)
    }


    /// Report a rejected frame back to the sender (and only to the sender).
    fn reject(&self, t: &str, e: HubError) -> Outcome {
        log_warn!("reject conn={} type={} code={}", self.conn_id, if t.is_empty() { "<none>" } else { t }, e.code.as_str());
        Outcome::reply(e.to_frame())
    }
}

/// Resolve the proof of a hello that waits for admission and join or refuse it. Closed mode
/// admits a key on the device allowlist under the same device id (a join ticket put it there, or
/// the Hub command line; [`allowlist::resolve`]); every other hello is `unauthorized`, closes with
/// 1008 and pins nothing. A store that does not answer closes 1013 [`CLOSE_STORE_UNAVAILABLE`] so the
/// gate tries again. Open mode admits every hello [`Session::on_frame`] let through.
pub async fn admit(hub: &Hub, session: &mut Session, pending: PendingHello) -> Outcome {
    let PendingHello { hello, credential } = pending;
    let closed = hub.admission() == Admission::Closed;
    let conn_id = session.conn_id;
    let Some(pool) = hub.store().pool() else {
        return if closed { admission_refusal(conn_id, &hello, ADMISSION_REFUSED.to_owned(), CLOSE_ADMISSION) } else { session.join(hub, hello, credential, None) };
    };
    if !closed {
        return session.join(hub, hello, credential, None);
    }
    let Some(proof) = credential.as_ref() else {
        return admission_refusal(conn_id, &hello, ADMISSION_REFUSED.to_owned(), CLOSE_ADMISSION);
    };
    // The allowlist: the same device id under exactly the allowlisted key. The Hub has no Rooms
    // (2026-12-05): the hello's `room` entered the signature verified above and nothing else.
    match allowlist::resolve(pool, &hello.device_id, &proof.key).await {
        Err(e) => store_unavailable(conn_id, &hello, e),
        Ok(allowlist::Resolved::Admit(row)) => {
            log_info!("admitted conn={conn_id} device={} as=device label={}", hello.device_id, row.label);
            session.join(hub, hello, credential, Some(Principal::Device))
        }
        Ok(allowlist::Resolved::KeyChanged) => admission_refusal(conn_id, &hello, format!("the key allowlisted for device {} differs from hello.auth.pub ({CLOSE_KEY_CHANGED})", hello.device_id), CLOSE_KEY_CHANGED),
        Ok(allowlist::Resolved::Unknown) => admission_refusal(conn_id, &hello, ADMISSION_REFUSED.to_owned(), CLOSE_ADMISSION),
    }
}

/// Apply one inbound text frame, admitting a hello that waits for it. The connection
/// task and the tests drive the same sequence.
pub async fn on_text_frame(hub: &Hub, session: &mut Session, text: &str) -> Outcome {
    let outcome = session.on_frame(hub, text);
    match session.take_pending() {
        Some(pending) => admit(hub, session, pending).await,
        None => outcome,
    }
}

/// Complete the closing handshake: write the Hub's Close frame (when the Hub initiated
/// the close), read until the peer's Close frame, then drop the socket. Bounded by
/// [`CLOSE_TIMEOUT`] so an unresponsive peer cannot keep the task alive.
pub(crate) async fn finish(mut socket: WebSocket, close: Option<Message>) {
    let handshake = async {
        if let Some(frame) = close {
            let _ = socket.send(frame).await;
        }
        loop {
            match socket.recv().await {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            }
        }
    };
    let _ = time::timeout(CLOSE_TIMEOUT, handshake).await;
}

fn text(frame: Value) -> Message {
    Message::Text(frame.to_string().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthRefusal;
    use crate::proto::Role;
    use serde_json::json;
    use tokio::sync::mpsc::Receiver;

    struct Rig {
        hub: Hub,
        session: Session,
        /// Everything the Hub queues for the rig's own connection.
        rx: Receiver<Message>,
    }

    fn rig() -> Rig {
        let hub = Hub::new();
        let conn_id = hub.alloc_conn_id();
        let (out, rx) = Outbound::channel(16);
        Rig { hub, session: Session::new(conn_id, out, ConnConfig::default()), rx }
    }

    fn hello(role: &str) -> String {
        json!({"t":"hello","role":role,"deviceId":"dev-1","name":"Dev One","room":"r1"}).to_string()
    }

    #[test]
    fn frame_before_hello_is_no_hello_and_closes() {
        let mut r = rig();
        let out = r.session.on_frame(&r.hub, r#"{"t":"op","opId":"o","kind":"send"}"#);
        assert_eq!(out.reply, Some(json!({"t":"error","code":"no_hello","message":"send hello before any other frame"})));
        assert_eq!(out.close.as_deref(), Some("no_hello"));
        assert!(!r.session.is_joined());
        // Other business types behave the same.
        for t in ["snapshot", "event", "receipt"] {
            let out = r.session.on_frame(&r.hub, &json!({"t":t}).to_string());
            assert_eq!(out.close.as_deref(), Some("no_hello"), "{t}");
        }
    }

    #[test]
    fn heartbeat_frames_are_accepted_at_any_time() {
        let mut r = rig();
        assert_eq!(r.session.on_frame(&r.hub, r#"{"t":"pong"}"#), Outcome::none());
        assert_eq!(r.session.on_frame(&r.hub, r#"{"t":"ping"}"#).reply, Some(json!({"t":"pong"})));
        assert!(r.session.on_frame(&r.hub, &hello("ctrl")).reply.is_some());
        assert_eq!(r.session.on_frame(&r.hub, r#"{"t":"ping"}"#).reply, Some(json!({"t":"pong"})));
        assert_eq!(r.session.on_frame(&r.hub, r#"{"t":"pong"}"#), Outcome::none());
    }

    #[test]
    fn bad_frames_are_reported_and_the_connection_stays_open() {
        let mut r = rig();
        r.session.on_frame(&r.hub, &hello("ctrl"));
        for (text, message) in [
            ("not json", "invalid JSON"),
            ("[1,2]", "frame must be a JSON object"),
            ("{\"t\":\"bogus\"}", "unknown frame type \"bogus\""),
            ("{}", "frame must be a JSON object"),
            (r#"{"t":"op","kind":"send"}"#, "unknown frame type \"op\""),
        ] {
            let out = r.session.on_frame(&r.hub, text);
            let reply = out.reply.expect("an error reply");
            assert_eq!(reply["t"], "error", "{text}");
            assert_eq!(reply["code"], "bad_message", "{text}");
            assert!(reply["message"].as_str().unwrap().contains(message), "{text}");
            assert_eq!(out.close, None, "{text} must keep the connection open");
        }
        // Still joined and usable afterwards.
        assert!(r.session.is_joined());
        assert_eq!(r.session.on_frame(&r.hub, r#"{"t":"ping"}"#).reply, Some(json!({"t":"pong"})));
    }

    #[test]
    fn second_hello_is_already_hello() {
        let mut r = rig();
        let first = r.session.on_frame(&r.hub, &hello("ctrl")).reply.expect("welcome");
        assert_eq!(first["t"], "welcome");
        let again = r.session.on_frame(&r.hub, &hello("host")).reply.expect("error");
        assert_eq!(again["code"], "already_hello");
        // The identity did not change: a frame type of the retired relay is answered as unknown.
        let snapshot = r.session.on_frame(&r.hub, &json!({"t":"snapshot","sessions":[]}).to_string());
        let err = snapshot.reply.expect("an unknown frame is answered");
        assert_eq!(err["code"], "bad_message");
    }

    #[test]
    fn hello_errors_leave_the_connection_usable() {
        let mut r = rig();
        let out = r.session.on_frame(&r.hub, r#"{"t":"hello","role":"host","deviceId":"dev"}"#);
        assert_eq!(out.reply.unwrap()["code"], "room_required");
        assert_eq!(out.close, None);
        let out = r.session.on_frame(&r.hub, r#"{"t":"hello","role":"root","deviceId":"dev","room":"r"}"#);
        assert_eq!(out.reply.unwrap()["code"], "bad_message");
        assert!(!r.session.is_joined());
        let welcome = r.session.on_frame(&r.hub, &hello("host")).reply.expect("welcome");
        assert_eq!(welcome["t"], "welcome");
        assert_eq!(welcome, json!({"t":"welcome","connId":1}));
        assert!(r.session.is_joined());
    }

    // ---- the hello credential -----------------------------------------------------------

    /// A rig whose Hub clock reads `ms`: the credential's `ts` is checked against it.
    fn clocked_rig(ms: u64) -> Rig {
        let hub = Hub::with_clock(Arc::new(move || ms));
        let conn_id = hub.alloc_conn_id();
        let (out, rx) = Outbound::channel(16);
        Rig { hub, session: Session::new(conn_id, out, ConnConfig::default()), rx }
    }

    /// The fixed vector of `drc-protocol` (`hello_auth_statement` test): RFC 8032 section 7.1
    /// key, the statement `{"deviceId":"dsh-a","nonce":…,"role":"host","room":"Home","ts":…}`.
    const VECTOR_AUTH: &str = r#""auth":{"keyId":"identity-1","pub":"11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo","sig":"no63v-4eML7DqJqTgvDJYDh9ME60rOh1sUGIaPgddeIUmPyFCuJ0r3YO8ncKuvQatRKtR92f_L8q9jKyDrc_BQ","ts":1700000000000,"nonce":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"}"#;
    const VECTOR_TS: u64 = 1_700_000_000_000;

    /// A hello of `device` carrying the vector credential (only the vector device verifies).
    fn signed_hello(device: &str, role: &str) -> String {
        format!(r#"{{"t":"hello","role":"{role}","deviceId":"{device}","name":"A","room":"Home",{VECTOR_AUTH}}}"#)
    }

    /// The vector key (RFC 8032 section 7.1 seed) and its public key, to sign a second statement
    /// here: the Hub's verification and the Node-produced vector meet on the same key.
    const SEED: [u8; 32] = [0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c, 0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae, 0x7f, 0x60];
    const VECTOR_PUB: &str = "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo";

    /// The vector hello as a frame, signed here for `nonce` (so a second connection can present
    /// a fresh nonce under the pinned key).
    fn signed_hello_frame(nonce: &[u8; 32]) -> Value {
        signed_hello_frame_with_session(nonce, None)
    }

    /// The same, with the optional sixth signed member `auth.session` (an account session).
    fn signed_hello_frame_with_session(nonce: &[u8; 32], session: Option<&[u8; 32]>) -> Value {
        use base64::Engine;
        use ed25519_dalek::Signer;
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        let session = session.map(|bytes| b64(bytes));
        let statement = drc_protocol::hello_auth_statement_with_session("Home", "dsh-a", Role::Host, &b64(nonce), session.as_deref(), VECTOR_TS);
        let sig = b64(&ed25519_dalek::SigningKey::from_bytes(&SEED).sign(statement.as_bytes()).to_bytes());
        let mut frame = json!({"t":"hello","role":"host","deviceId":"dsh-a","name":"B","room":"Home","auth":{"keyId":"identity-1","pub":VECTOR_PUB,"sig":sig,"ts":VECTOR_TS,"nonce":b64(nonce)}});
        if let Some(session) = session {
            frame["auth"]["session"] = json!(session);
        }
        frame
    }

    #[test]
    fn a_signed_hello_is_authenticated_pins_its_key_and_replaces_the_devices_connection() {
        let mut r = clocked_rig(VECTOR_TS);
        let out = r.session.on_frame(&r.hub, &signed_hello("dsh-a", "host"));
        assert_eq!(out, Outcome::reply(json!({"t":"welcome","connId":1})));
        assert!(r.hub.is_pinned("dsh-a"), "the credential verified and pinned the key");
        assert!(r.session.is_joined());
        // A second connection with a fresh nonce under the pinned key: the authenticated hello
        // replaces the first connection (1008).
        let hub = r.hub;
        let mut s = Session::new(hub.alloc_conn_id(), Outbound::channel(16).0, ConnConfig::default());
        let out = s.on_frame(&hub, &signed_hello_frame(&[9u8; 32]).to_string());
        assert_eq!(out.reply, Some(json!({"t":"welcome","connId":2})));
        assert_eq!(out.close, None);
        assert!(matches!(r.rx.try_recv(), Ok(Message::Close(Some(f))) if f.code == 1008 && f.reason == "replaced by a new connection"));
    }

    // ---- admission ---------------------------------------------------------------------

    /// A rig whose Hub runs in `mode` on the vector clock.
    fn admission_rig(mode: Admission) -> Rig {
        let r = clocked_rig(VECTOR_TS);
        r.hub.set_admission(mode);
        r
    }

    #[test]
    fn in_closed_mode_a_hello_without_proof_is_unauthorized_and_pins_nothing() {
        let mut r = admission_rig(Admission::Closed);
        assert_eq!(r.hub.admission(), Admission::Closed);
        let out = r.session.on_frame(&r.hub, &hello("ctrl"));
        assert_eq!(out.reply.as_ref().and_then(|e| e["code"].as_str()), Some("unauthorized"));
        assert_eq!(out.reply.as_ref().and_then(|e| e["message"].as_str()), Some(ADMISSION_REFUSED));
        assert_eq!(out.close, Some(CLOSE_ADMISSION), "the 1008 close reason");
        assert!(!r.session.is_joined());
        assert_eq!(r.hub.peer_counts().ctrl, 0, "the stranger is not registered");
        // Nothing was pinned: once open, a plain hello of the same device id still joins.
        r.hub.set_admission(Admission::Open);
        let mut later = Session::new(r.hub.alloc_conn_id(), Outbound::channel(16).0, ConnConfig::default());
        assert_eq!(later.on_frame(&r.hub, &hello("ctrl")).reply.unwrap()["t"], "welcome");
    }

    #[test]
    fn in_closed_mode_a_signed_hello_without_proof_is_refused_with_the_admission_text_and_pins_nothing() {
        let mut r = admission_rig(Admission::Closed);
        let out = r.session.on_frame(&r.hub, &signed_hello("dsh-a", "host"));
        assert_eq!((out.reply.as_ref().and_then(|e| e["message"].as_str()), out.close), (Some(ADMISSION_REFUSED), Some(CLOSE_ADMISSION)));
        assert!(!r.session.is_joined());
        // A pinned key would make this plain hello of the same device fail as "device key
        // required"; the refused stranger pinned nothing, so in open mode it joins.
        r.hub.set_admission(Admission::Open);
        let mut later = Session::new(r.hub.alloc_conn_id(), Outbound::channel(16).0, ConnConfig::default());
        let plain = json!({"t":"hello","role":"host","deviceId":"dsh-a","name":"A","room":"Home"});
        assert_eq!(later.on_frame(&r.hub, &plain.to_string()).reply.unwrap()["t"], "welcome");
        // The refusal left the session unjoined and its queue in place, so a later hello on the
        // same connection is examined again (here: refused the same way while the Hub is closed).
        r.hub.set_admission(Admission::Closed);
        let again = r.session.on_frame(&r.hub, &hello("ctrl"));
        assert_eq!((again.reply.as_ref().and_then(|e| e["message"].as_str()), again.close), (Some(ADMISSION_REFUSED), Some(CLOSE_ADMISSION)));
        assert!(!r.session.is_joined());
    }

    #[test]
    fn in_open_mode_a_hello_joins_as_before_and_nothing_waits_for_admission() {
        let mut r = admission_rig(Admission::Open);
        assert_eq!(Hub::new().admission(), Admission::Open, "the library default is open; the setting's default is closed in main");
        let plain = r.session.on_frame(&r.hub, &hello("ctrl"));
        assert!(plain.close.is_none() && r.session.is_joined());
        let mut signed_rig = admission_rig(Admission::Open);
        let signed_out = signed_rig.session.on_frame(&signed_rig.hub, &signed_hello("dsh-a", "host"));
        assert!(signed_out.reply.is_some_and(|w| w["t"] == "welcome") && signed_out.close.is_none());
        assert!(signed_rig.session.take_pending().is_none());
    }

    #[test]
    fn admission_modes_and_refusal_texts_match_the_record() {
        assert_eq!(Admission::parse("closed"), Ok(Admission::Closed));
        assert_eq!(Admission::parse(" Open "), Ok(Admission::Open));
        assert_eq!(Admission::parse("OPEN"), Ok(Admission::Open));
        assert!(Admission::parse("maybe").unwrap_err().contains("open or closed"));
        assert_eq!(ADMISSION_REFUSED, "this Hub admits allowlisted devices only");
        assert!(SESSION_HELLO_REFUSED.contains("hello.auth.session"));
        assert_eq!(CLOSE_ADMISSION, "admission refused");
    }

    /// A hello whose verified credential carries an account session is refused in both modes
    /// (2026-12-05: accounts sign in on the web only), before anything is pinned, and waits for
    /// no store.
    #[test]
    fn a_hello_that_carries_an_account_session_is_refused_in_every_mode_and_pins_nothing() {
        for mode in [Admission::Open, Admission::Closed] {
            let mut r = admission_rig(mode);
            let out = r.session.on_frame(&r.hub, &signed_hello_frame_with_session(&[3u8; 32], Some(&[5u8; 32])).to_string());
            assert_eq!(out.reply.as_ref().and_then(|e| e["code"].as_str()), Some("unauthorized"), "{mode:?}");
            assert_eq!(out.reply.as_ref().and_then(|e| e["message"].as_str()), Some(SESSION_HELLO_REFUSED), "{mode:?}");
            assert_eq!(out.close, Some(CLOSE_ADMISSION), "{mode:?}");
            assert!(!r.session.is_joined() && r.session.take_pending().is_none(), "{mode:?}");
            assert!(!r.hub.is_pinned("dsh-a"), "{mode:?}: nothing was pinned");
            assert_eq!(r.hub.peer_counts(), crate::hub::PeerCounts::default(), "{mode:?}");
        }
        // The same key and device without a session joins in open mode: the refusal was the session's.
        let mut r = admission_rig(Admission::Open);
        let out = r.session.on_frame(&r.hub, &signed_hello_frame(&[4u8; 32]).to_string());
        assert_eq!(out.reply.and_then(|w| w["t"].as_str().map(str::to_owned)).as_deref(), Some("welcome"));
    }

    #[test]
    fn a_hello_whose_credential_does_not_verify_is_unauthorized_and_closes_1008() {
        // The statement binds the device id: the vector signature does not cover "dsh-b".
        let mut r = clocked_rig(VECTOR_TS);
        let out = r.session.on_frame(&r.hub, &signed_hello("dsh-b", "host"));
        assert_eq!(out.reply, Some(HubError::unauthorized(AuthRefusal::Signature.message()).to_frame()));
        assert_eq!(out.close, Some("hello auth signature invalid"));
        assert!(!r.session.is_joined());
        assert_eq!(r.hub.peer_counts(), crate::hub::PeerCounts::default(), "nothing was pinned or registered");
        // A timestamp outside the five-minute window is refused before the signature is read.
        let mut stale = clocked_rig(VECTOR_TS + drc_protocol::HELLO_AUTH_MAX_SKEW_MS + 1);
        let out = stale.session.on_frame(&stale.hub, &signed_hello("dsh-a", "host"));
        assert_eq!(out.reply, Some(HubError::unauthorized(AuthRefusal::Stale.message()).to_frame()));
        assert_eq!(out.close, Some("hello auth timestamp outside the window"));
        assert!(!stale.session.is_joined());
    }

    #[test]
    fn a_plain_hello_of_a_pinned_device_is_refused_until_it_presents_its_key() {
        let hub = Hub::with_clock(Arc::new(|| VECTOR_TS));
        let (a_out, _a_rx) = Outbound::channel(16);
        let mut a = Session::new(hub.alloc_conn_id(), a_out, ConnConfig::default());
        assert!(a.on_frame(&hub, &signed_hello("dsh-a", "host")).reply.is_some_and(|w| w["t"] == "welcome"));
        // A look-alike under the pinned id, without a credential: refused and closed, nothing registered.
        let (b_out, _b_rx) = Outbound::channel(16);
        let mut b = Session::new(hub.alloc_conn_id(), b_out, ConnConfig::default());
        let out = b.on_frame(&hub, r#"{"t":"hello","role":"ctrl","deviceId":"dsh-a","name":"look-alike","room":"Home"}"#);
        assert_eq!(out.reply.as_ref().and_then(|e| e["code"].as_str()), Some("unauthorized"));
        assert_eq!(out.close, Some("device key required"));
        assert!(!b.is_joined());
        assert_eq!(hub.peer_counts(), crate::hub::PeerCounts { host: 1, ctrl: 0, both: 0 }, "the pinned device keeps its one connection");
        // Another device may still hello without a credential.
        let (c_out, _c_rx) = Outbound::channel(16);
        let mut c = Session::new(hub.alloc_conn_id(), c_out, ConnConfig::default());
        assert!(c.on_frame(&hub, r#"{"t":"hello","role":"ctrl","deviceId":"dsh-b","name":"B","room":"Home"}"#).reply.is_some_and(|w| w["t"] == "welcome"));
    }

    #[test]
    fn a_malformed_credential_is_bad_message_and_the_connection_stays_usable() {
        let mut r = clocked_rig(VECTOR_TS);
        let out = r.session.on_frame(&r.hub, r#"{"t":"hello","role":"host","deviceId":"dsh-a","name":"A","room":"Home","auth":{"keyId":"k"}}"#);
        assert_eq!((out.reply.as_ref().and_then(|e| e["code"].as_str()), out.close), (Some("bad_message"), None));
        let out = r.session.on_frame(&r.hub, r#"{"t":"hello","role":"host","deviceId":"dsh-a","name":"A","room":"Home","auth":"sig"}"#);
        assert_eq!((out.reply.as_ref().and_then(|e| e["code"].as_str()), out.close), (Some("bad_message"), None));
        assert!(!r.session.is_joined());
        // The same connection may hello again, with a well-formed credential.
        let out = r.session.on_frame(&r.hub, &signed_hello("dsh-a", "host"));
        assert_eq!(out.reply, Some(json!({"t":"welcome","connId":1})));
        assert!(r.hub.is_pinned("dsh-a"), "the well-formed credential pinned the key");
    }

    #[test]
    fn a_replayed_credential_is_refused_on_another_connection() {
        let hub = Hub::with_clock(Arc::new(|| VECTOR_TS));
        let (a_out, _a_rx) = Outbound::channel(16);
        let mut a = Session::new(hub.alloc_conn_id(), a_out, ConnConfig::default());
        assert!(a.on_frame(&hub, &signed_hello("dsh-a", "host")).reply.is_some_and(|w| w["t"] == "welcome"));
        // The same signed hello on a second connection: the nonce was accepted inside its window.
        let (b_out, _b_rx) = Outbound::channel(16);
        let mut b = Session::new(hub.alloc_conn_id(), b_out, ConnConfig::default());
        let out = b.on_frame(&hub, &signed_hello("dsh-a", "host"));
        assert_eq!(out.reply.as_ref().and_then(|e| e["code"].as_str()), Some("unauthorized"));
        assert_eq!(out.close, Some("hello auth replay"));
        assert!(!b.is_joined());
        assert_eq!(hub.peer_counts(), crate::hub::PeerCounts { host: 1, ctrl: 0, both: 0 }, "the first connection stays the live one");
    }

    #[test]
    fn heartbeat_drops_after_two_missed_pongs() {
        let mut hb = Heartbeat::new(2);
        assert_eq!(hb.tick(), HeartbeatAction::Ping);
        assert_eq!(hb.tick(), HeartbeatAction::Ping);
        hb.on_pong();
        assert_eq!(hb.tick(), HeartbeatAction::Ping);
        assert_eq!(hb.tick(), HeartbeatAction::Ping);
        assert_eq!(hb.tick(), HeartbeatAction::Drop);
        assert_eq!(hb.tick(), HeartbeatAction::Drop);
        hb.on_pong();
        assert_eq!(hb.tick(), HeartbeatAction::Ping);
    }

    #[test]
    fn an_unknown_type_closes_before_the_hello_and_is_answered_after_it() {
        let long_t = "x".repeat(100);
        // Rule 1: before the hello every other frame closes with no_hello, known or not.
        let mut r = rig();
        let closed = r.session.on_frame(&r.hub, &json!({"t": long_t}).to_string());
        assert_eq!(closed.reply.as_ref().and_then(|f| f["code"].as_str()), Some("no_hello"));
        assert!(closed.close.is_some() && !r.session.is_joined());
        // After the hello the connection stays; the reply names at most 32 characters of the type.
        let mut j = admission_rig(Admission::Open);
        j.session.on_frame(&j.hub, &hello("ctrl"));
        let out = j.session.on_frame(&j.hub, &json!({"t": long_t}).to_string());
        let msg = out.reply.unwrap()["message"].as_str().unwrap().to_owned();
        assert!(msg.contains(&"x".repeat(32)) && !msg.contains(&"x".repeat(33)), "{msg}");
        assert!(out.close.is_none(), "{msg}");
    }
}
