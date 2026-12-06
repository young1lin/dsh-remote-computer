//! The wire frames of the gateway line of 2026-12-03 (`docs/designs/gateway-final-2026-12-03.md`,
//! `protocol/page-tunnel-v0.md`): the hello a tunnel gate sends, the welcome the Hub
//! answers, the heartbeat and the error frame. One schema for the Hub (it validates with it), the Rust
//! gate and its client core (they build the hello with it); the TypeScript side signs the same
//! statement in `packages/drc-client-ts/src/shared/hello-auth.ts`.
//!
//! Every frame is a JSON object `{"t": "<type>", ...}` with camelCase fields, carried as a text frame
//! of the `/tunnel` WebSocket. The fixtures under `tests/vectors/` are the compatibility vectors
//! (`tests/vectors.rs`).

use serde::{Deserialize, Serialize, Serializer};
use serde_json::{json, Value};

/// Connection identifier assigned by the Hub at connect time, before hello.
pub type ConnId = u64;

// Frame types.
pub const T_HELLO: &str = "hello";
pub const T_WELCOME: &str = "welcome";
pub const T_PING: &str = "ping";
pub const T_PONG: &str = "pong";
pub const T_ERROR: &str = "error";

/// At most this many capability strings in a hello.
pub const CAPS_MAX: usize = 8;
/// Longest capability string: `a-z`, `0-9`, `.` and `-` only.
pub const CAP_MAX_CHARS: usize = 24;

/// Role of a peer as declared in `hello.role`. `Both` is a device that is a host and a controller at
/// the same time. A tunnel gate is a `host`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Host,
    Ctrl,
    Both,
}

impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "host" => Some(Role::Host),
            "ctrl" => Some(Role::Ctrl),
            "both" => Some(Role::Both),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Host => "host",
            Role::Ctrl => "ctrl",
            Role::Both => "both",
        }
    }

    /// Declares itself a host.
    pub fn is_host(self) -> bool {
        matches!(self, Role::Host | Role::Both)
    }

    /// Declares itself a controller.
    pub fn is_ctrl(self) -> bool {
        matches!(self, Role::Ctrl | Role::Both)
    }
}

/// The `code` of an `error` frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    /// A frame that is not what the protocol allows.
    BadMessage,
    /// A second `hello` on a connection.
    AlreadyHello,
    /// A frame before the `hello`.
    NoHello,
    /// `hello.room` is missing or empty.
    RoomRequired,
    /// The hello was refused: a credential that does not verify, a device this Hub does not admit.
    Unauthorized,
}

impl ErrorCode {
    /// The code a frame carries; one this crate does not know reads as `BadMessage`.
    pub fn parse(s: &str) -> Self {
        match s {
            "already_hello" => ErrorCode::AlreadyHello,
            "no_hello" => ErrorCode::NoHello,
            "room_required" => ErrorCode::RoomRequired,
            "unauthorized" => ErrorCode::Unauthorized,
            _ => ErrorCode::BadMessage,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::BadMessage => "bad_message",
            ErrorCode::AlreadyHello => "already_hello",
            ErrorCode::NoHello => "no_hello",
            ErrorCode::RoomRequired => "room_required",
            ErrorCode::Unauthorized => "unauthorized",
        }
    }
}

impl Serialize for ErrorCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// An error reported back on the connection as `{"t":"error","code","message"}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubError {
    pub code: ErrorCode,
    pub message: String,
}

impl HubError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        HubError { code, message: message.into() }
    }

    pub fn bad_message(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadMessage, message)
    }

    pub fn already_hello() -> Self {
        Self::new(ErrorCode::AlreadyHello, "hello was already accepted on this connection")
    }

    pub fn no_hello() -> Self {
        Self::new(ErrorCode::NoHello, "send hello before any other frame")
    }

    pub fn room_required() -> Self {
        Self::new(ErrorCode::RoomRequired, "hello.room must be a non-empty string")
    }

    /// A hello this Hub refuses (a credential that does not verify, a device or an account it
    /// does not admit); the Hub closes the socket with a 1008 reason right after the frame.
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unauthorized, message)
    }

    pub fn to_frame(&self) -> Value {
        json!({ "t": T_ERROR, "code": self.code, "message": self.message })
    }
}

/// Parsed `hello` fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub role: Role,
    pub device_id: String,
    pub name: String,
    pub room: String,
    /// The device credential, when the hello carried `auth`. Parsed for shape only; the Hub
    /// verifies the signature (`dsh-remote-hub::auth`) and pins the key.
    pub auth: Option<HelloAuth>,
    /// The advertised capability strings (`caps`), empty when the hello carried none. Validated by
    /// `parse_caps`; a receiver ignores the ones it does not know.
    pub caps: Vec<String>,
}

/// Maximum length of `deviceId`, `name` and `room`.
pub const MAX_HELLO_FIELD_LEN: usize = 256;

// ---- the hello credential ----------------------------------------------------------------
//
// Wire shape (JSON):
//
//     "auth": { "keyId": "<label>", "pub": "<base64url>", "sig": "<base64url>",
//               "ts": <ms since the epoch>, "nonce": "<base64url>", "session": "<token>" }
//
// - `pub`  base64url (RFC 4648 section 5, alphabet A-Z a-z 0-9 - _, NO padding) of the raw
//          32-byte Ed25519 verifying key: exactly 43 characters.
// - `sig`  base64url, no padding, of the 64-byte Ed25519 signature over the statement below:
//          exactly 86 characters.
// - `nonce` base64url, no padding, of 32 fresh random bytes per connection: exactly 43
//          characters. It is signed and the Hub accepts it once per device while the statement
//          is valid, so a captured hello cannot be replayed onto another connection.
// - `ts`   milliseconds since the epoch; the Hub accepts `|now - ts| <= HELLO_AUTH_MAX_SKEW_MS`.
// - `keyId` a client-chosen label for the key (1..=64 printable characters), not signed: the
//          pinned public key is the identity, the label only tells keys of one device apart.
// - `session` (optional) the login token of a Hub account (the value of a `plugin` login, 43
//          base64url characters): the proof that the signing key acts for that account. Present,
//          it is the sixth signed member, so a stolen token cannot enrol another key into the
//          account; absent, the statement keeps its five members and older signatures stay valid.
//          The Hub reads the members it knows by name and ignores any other, so a later member can
//          be added without breaking older Hubs.
//
// Canonical statement (the signed bytes are its UTF-8 encoding): one JSON object with five
// members, or six when the hello carries `auth.session`, in lexical key order, no whitespace,
// strings escaped per RFC 8785 (JCS): `"` and `\` escaped, control characters as `\b \t \n \f \r`
// or `\u00xx` with lowercase hex, everything else literal UTF-8; `ts` is an unsigned integer
// literal.
//
//     {"deviceId":"<hello.deviceId>","nonce":"<auth.nonce>","role":"<hello.role>","room":"<hello.room>","ts":<auth.ts>}
//     {"deviceId":"<hello.deviceId>","nonce":"<auth.nonce>","role":"<hello.role>","room":"<hello.room>","session":"<auth.session>","ts":<auth.ts>}
//
// Example (the fixed vector of the tests): seed 9d61b19d...7f60 (RFC 8032 section 7.1),
//
//     statement  {"deviceId":"dsh-a","nonce":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8","role":"host","room":"Home","ts":1700000000000}
//     pub        11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo
//     sig        no63v-4eML7DqJqTgvDJYDh9ME60rOh1sUGIaPgddeIUmPyFCuJ0r3YO8ncKuvQatRKtR92f_L8q9jKyDrc_BQ
//
// `serde_json::Value::to_string` with the members inserted in that order produces exactly
// these bytes; Node's `JSON.stringify` on an object literal with the same member order does too.

/// The signed statement is valid at most this far from the Hub's clock, either direction.
pub const HELLO_AUTH_MAX_SKEW_MS: u64 = 5 * 60 * 1000;
/// Raw byte length of the Ed25519 verifying key (`auth.pub`) and of `auth.nonce`.
pub const HELLO_AUTH_KEY_BYTES: usize = 32;
/// Raw byte length of the Ed25519 signature (`auth.sig`).
pub const HELLO_AUTH_SIG_BYTES: usize = 64;
/// Longest `auth.keyId`.
pub const HELLO_AUTH_KEY_ID_MAX_CHARS: usize = 64;

/// The `auth` object of a hello, parsed for shape (encodings and lengths checked, signature
/// not verified).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelloAuth {
    pub key_id: String,
    /// base64url, no padding, of the raw 32-byte Ed25519 verifying key.
    pub public_key: String,
    /// base64url, no padding, of the 64-byte Ed25519 signature over `hello_auth_statement`.
    pub signature: String,
    /// ms since the epoch.
    pub ts: u64,
    /// base64url, no padding, of the 32-byte per-connection nonce.
    pub nonce: String,
    /// The login token of a Hub account (`auth.session`), when the hello carries one: the sixth
    /// signed member. Unpadded base64url of 32 bytes, exactly 43 characters. The format stays
    /// for the vectors; the Hub of the gateway line refuses a hello that carries one (2026-12-05).
    pub session: Option<String>,
}

/// The canonical statement a hello credential signs (see the section comment above for the
/// exact form); the signature is Ed25519 over its UTF-8 bytes.
pub fn hello_auth_statement(room: &str, device_id: &str, role: Role, nonce: &str, ts: u64) -> String {
    hello_auth_statement_with_session(room, device_id, role, nonce, None, ts)
}

/// The canonical statement with the optional sixth member `session` (the token text as the
/// client sends it); `None` is the five-member statement.
pub fn hello_auth_statement_with_session(room: &str, device_id: &str, role: Role, nonce: &str, session: Option<&str>, ts: u64) -> String {
    // Members sorted into lexical order whatever the map's own order (serde_json may preserve
    // insertion order); serde_json escapes exactly the JCS set.
    let mut members = vec![
        ("deviceId", json!(device_id)),
        ("nonce", json!(nonce)),
        ("role", json!(role.as_str())),
        ("room", json!(room)),
    ];
    if let Some(session) = session {
        members.push(("session", json!(session)));
    }
    members.push(("ts", json!(ts)));
    members.sort_by(|a, b| a.0.cmp(b.0));
    let statement = members.into_iter().map(|(key, value)| (key.to_owned(), value)).collect::<serde_json::Map<String, Value>>();
    Value::Object(statement).to_string()
}

/// Whether `ts` lies within `HELLO_AUTH_MAX_SKEW_MS` of `now_ms` (either direction).
pub fn hello_auth_ts_fresh(ts: u64, now_ms: u64) -> bool {
    now_ms.abs_diff(ts) <= HELLO_AUTH_MAX_SKEW_MS
}

/// `text` is unpadded base64url of exactly `bytes` bytes.
pub fn is_base64url_raw(text: &str, bytes: usize) -> bool {
    text.len() == bytes.div_ceil(3) * 4 - (3 - bytes % 3) % 4 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse_hello_auth(frame: &Value) -> Result<HelloAuth, HubError> {
    let auth = &frame["auth"];
    let string = |key: &str| auth.get(key).and_then(Value::as_str).map(str::to_owned).ok_or_else(|| HubError::bad_message(format!("hello.auth.{key} must be a string")));
    let key_id = string("keyId")?;
    if key_id.is_empty() || key_id.chars().count() > HELLO_AUTH_KEY_ID_MAX_CHARS || key_id.chars().any(char::is_control) {
        return Err(HubError::bad_message(format!("hello.auth.keyId must be 1 to {HELLO_AUTH_KEY_ID_MAX_CHARS} printable characters")));
    }
    let public_key = string("pub")?;
    if !is_base64url_raw(&public_key, HELLO_AUTH_KEY_BYTES) {
        return Err(HubError::bad_message("hello.auth.pub must be unpadded base64url of a 32-byte Ed25519 public key"));
    }
    let signature = string("sig")?;
    if !is_base64url_raw(&signature, HELLO_AUTH_SIG_BYTES) {
        return Err(HubError::bad_message("hello.auth.sig must be unpadded base64url of a 64-byte Ed25519 signature"));
    }
    let nonce = string("nonce")?;
    if !is_base64url_raw(&nonce, HELLO_AUTH_KEY_BYTES) {
        return Err(HubError::bad_message("hello.auth.nonce must be unpadded base64url of 32 bytes"));
    }
    let ts = auth.get("ts").and_then(Value::as_u64).ok_or_else(|| HubError::bad_message("hello.auth.ts must be a non-negative integer (ms since the epoch)"))?;
    // Absent and null mean no session token (the five-member statement).
    let session = match auth.get("session").filter(|s| !s.is_null()) {
        None => None,
        Some(Value::String(session)) if is_base64url_raw(session, HELLO_AUTH_KEY_BYTES) => Some(session.clone()),
        Some(Value::String(_)) => return Err(HubError::bad_message("hello.auth.session must be unpadded base64url of 32 bytes")),
        Some(_) => return Err(HubError::bad_message("hello.auth.session must be a string")),
    };
    Ok(HelloAuth { key_id, public_key, signature, ts, nonce, session })
}

/// Type of a frame, or `None` when the value is not an object with a string `t`.
pub fn frame_type(frame: &Value) -> Option<&str> {
    frame.as_object()?.get("t")?.as_str()
}

/// String field access; `None` when absent or not a string.
pub fn str_field<'a>(frame: &'a Value, key: &str) -> Option<&'a str> {
    frame.as_object()?.get(key)?.as_str()
}

/// Parse one text frame. Anything other than a JSON object with a string `t` is `bad_message`.
pub fn parse_frame(text: &str) -> Result<Value, HubError> {
    let frame: Value =
        serde_json::from_str(text).map_err(|e| HubError::bad_message(format!("invalid JSON: {e}")))?;
    if frame_type(&frame).is_none() {
        return Err(HubError::bad_message(
            "frame must be a JSON object with a string \"t\"",
        ));
    }
    Ok(frame)
}

fn bounded(field: &str, value: &str) -> Result<String, HubError> {
    if value.chars().count() > MAX_HELLO_FIELD_LEN {
        Err(HubError::bad_message(format!("{field} must not exceed {MAX_HELLO_FIELD_LEN} characters")))
    } else {
        Ok(value.to_owned())
    }
}

/// Validate a `hello` frame. A missing or empty `room` is `room_required`; every other
/// problem is `bad_message`. A missing `name` defaults to the device id. A present `auth`
/// is checked for shape (`HelloAuth`); the Hub verifies its signature.
pub fn parse_hello(frame: &Value) -> Result<Hello, HubError> {
    let role = match str_field(frame, "role") {
        Some(role) => Role::parse(role)
            .ok_or_else(|| HubError::bad_message("hello.role must be \"host\", \"ctrl\" or \"both\""))?,
        None => return Err(HubError::bad_message("hello.role must be \"host\", \"ctrl\" or \"both\"")),
    };
    let room = match str_field(frame, "room") {
        Some(room) if !room.is_empty() => room,
        _ => return Err(HubError::room_required()),
    };
    let device_id = match str_field(frame, "deviceId") {
        Some(id) if !id.is_empty() => id,
        _ => return Err(HubError::bad_message("hello.deviceId must be a non-empty string")),
    };
    let name = str_field(frame, "name").unwrap_or(device_id);
    // An optional credential object; anything but an object (or a malformed one) is bad_message.
    let auth = match frame.get("auth") {
        None | Some(Value::Null) => None,
        Some(Value::Object(_)) => Some(parse_hello_auth(frame)?),
        Some(_) => return Err(HubError::bad_message("hello.auth must be an object")),
    };
    Ok(Hello {
        role,
        device_id: bounded("hello.deviceId", device_id)?,
        name: bounded("hello.name", name)?,
        room: bounded("hello.room", room)?,
        auth,
        caps: parse_caps(frame)?,
    })
}

/// The optional `caps` array of a hello. Absent or `null` is empty; otherwise an array of at
/// most `CAPS_MAX` unique strings, each 1..=`CAP_MAX_CHARS` characters of `a-z`, `0-9`, `.` or
/// `-`. Anything else is `bad_message`. Unknown strings are kept as they are: a receiver ignores
/// the capabilities it does not know.
pub fn parse_caps(frame: &Value) -> Result<Vec<String>, HubError> {
    let items = match frame.get("caps") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err(HubError::bad_message("hello.caps must be an array of at most 8 capability strings")),
    };
    if items.len() > CAPS_MAX {
        return Err(HubError::bad_message("hello.caps must list at most 8 capabilities"));
    }
    let mut caps: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let cap = item
            .as_str()
            .filter(|cap| cap_name_ok(cap))
            .ok_or_else(|| HubError::bad_message("hello.caps items must match ^[a-z0-9.-]{1,24}$"))?;
        if caps.iter().any(|known| known == cap) {
            return Err(HubError::bad_message("hello.caps items must be unique"));
        }
        caps.push(cap.to_owned());
    }
    Ok(caps)
}

fn cap_name_ok(cap: &str) -> bool {
    !cap.is_empty() && cap.len() <= CAP_MAX_CHARS && cap.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

/// The `welcome` frame of an accepted hello: the connection's id. The Hub tells a connection of
/// no other connection.
pub fn welcome_frame(conn_id: ConnId) -> Value {
    json!({ "t": T_WELCOME, "connId": conn_id })
}

pub fn ping_frame() -> Value {
    json!({ "t": T_PING })
}

pub fn pong_frame() -> Value {
    json!({ "t": T_PONG })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_frame_rejects_non_objects_and_missing_t() {
        assert_eq!(parse_frame("not json").unwrap_err().code, ErrorCode::BadMessage);
        assert_eq!(parse_frame("[1,2]").unwrap_err().code, ErrorCode::BadMessage);
        assert_eq!(parse_frame("\"hello\"").unwrap_err().code, ErrorCode::BadMessage);
        assert_eq!(parse_frame("{}").unwrap_err().code, ErrorCode::BadMessage);
        assert_eq!(parse_frame("{\"t\":1}").unwrap_err().code, ErrorCode::BadMessage);
        let ok = parse_frame("{\"t\":\"later.frame\",\"extra\":true}").unwrap();
        assert_eq!(frame_type(&ok), Some("later.frame"));
    }

    #[test]
    fn parse_hello_requires_room_device_and_known_role() {
        let ok = parse_hello(&json!({
            "t": "hello", "role": "ctrl", "deviceId": "d1", "name": "Laptop", "room": "r1"
        }))
        .unwrap();
        assert_eq!(ok, Hello { role: Role::Ctrl, device_id: "d1".into(), name: "Laptop".into(), room: "r1".into(), auth: None, caps: vec![] });

        // name is optional and falls back to the device id
        assert_eq!(parse_hello(&json!({"role":"host","deviceId":"d1","room":"r1"})).unwrap().name, "d1");

        let no_room = parse_hello(&json!({"role":"host","deviceId":"d1","room":""})).unwrap_err();
        assert_eq!(no_room.code, ErrorCode::RoomRequired);
        assert_eq!(parse_hello(&json!({"role":"host","deviceId":"d1"})).unwrap_err().code, ErrorCode::RoomRequired);

        let bad_role = parse_hello(&json!({"role":"admin","deviceId":"d1","room":"r1"})).unwrap_err();
        assert_eq!(bad_role.code, ErrorCode::BadMessage);
        assert_eq!(bad_role.message, "hello.role must be \"host\", \"ctrl\" or \"both\"");
        // "both" is a host and a controller at once, and serialises as such in rosters.
        let both = parse_hello(&json!({"t":"hello","role":"both","deviceId":"d1","room":"r1"})).unwrap();
        assert_eq!(both.role, Role::Both);
        assert!(Role::Both.is_host() && Role::Both.is_ctrl());
        assert!(Role::Host.is_host() && !Role::Host.is_ctrl());
        assert!(Role::Ctrl.is_ctrl() && !Role::Ctrl.is_host());
        assert_eq!(Role::Both.as_str(), "both");
        assert_eq!(json!({"role": Role::Both})["role"], "both");
        let no_device = parse_hello(&json!({"role":"host","room":"r1"})).unwrap_err();
        assert_eq!(no_device.code, ErrorCode::BadMessage);
        let long = "x".repeat(MAX_HELLO_FIELD_LEN + 1);
        assert_eq!(parse_hello(&json!({"role":"host","deviceId":long,"room":"r1"})).unwrap_err().code, ErrorCode::BadMessage);
    }

    /// The fixed cross-implementation vector of the hello credential: RFC 8032 section 7.1
    /// seed 9d61b19d...7f60, verified here for the statement bytes, in the Hub
    /// (`dsh-remote-hub::auth`) for the signature under ed25519-dalek, and in the gate's client
    /// core (`drc-client-core::hello_auth`) and its TypeScript twin for both.
    const VECTOR_PUB: &str = "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo";
    const VECTOR_NONCE: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
    const VECTOR_SIG: &str = "no63v-4eML7DqJqTgvDJYDh9ME60rOh1sUGIaPgddeIUmPyFCuJ0r3YO8ncKuvQatRKtR92f_L8q9jKyDrc_BQ";
    const VECTOR_TS: u64 = 1_700_000_000_000;
    /// The sixth member of the second fixed vector (32 zero bytes, base64url).
    const VECTOR_SESSION: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn vector_auth() -> Value {
        json!({ "keyId": "identity-1", "pub": VECTOR_PUB, "sig": VECTOR_SIG, "ts": VECTOR_TS, "nonce": VECTOR_NONCE })
    }

    #[test]
    fn hello_auth_statement_is_the_fixed_canonical_form() {
        assert_eq!(
            hello_auth_statement("Home", "dsh-a", Role::Host, VECTOR_NONCE, VECTOR_TS),
            r#"{"deviceId":"dsh-a","nonce":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8","role":"host","room":"Home","ts":1700000000000}"#
        );
        // Lexical member order whatever the arguments, JCS escaping (literal UTF-8, `\u00xx` for a
        // control character without a shorthand, a JSON `\n` for a newline, `\"` for a quote), no
        // whitespace, integer ts.
        assert_eq!(
            hello_auth_statement("r\u{1}\"/", "\u{4e2d}\n", Role::Ctrl, "n", 7),
            "{\"deviceId\":\"\u{4e2d}\\n\",\"nonce\":\"n\",\"role\":\"ctrl\",\"room\":\"r\\u0001\\\"/\",\"ts\":7}"
        );
        // The sixth member sits between `room` and `ts`; without a session the bytes are the
        // five-member statement, so a signature that covers it stays valid.
        assert_eq!(
            hello_auth_statement_with_session("Home", "dsh-a", Role::Host, VECTOR_NONCE, Some(VECTOR_SESSION), VECTOR_TS),
            "{\"deviceId\":\"dsh-a\",\"nonce\":\"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8\",\"role\":\"host\",\"room\":\"Home\",\"session\":\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\",\"ts\":1700000000000}"
        );
        assert_eq!(hello_auth_statement_with_session("r", "d", Role::Ctrl, "n", None, 7), hello_auth_statement("r", "d", Role::Ctrl, "n", 7));
    }

    #[test]
    fn hello_auth_parses_for_shape_and_refuses_malformed_objects() {
        let hello = parse_hello(&json!({"t":"hello","role":"host","deviceId":"dsh-a","room":"Home","auth": vector_auth()})).unwrap();
        let auth = hello.auth.expect("auth is parsed");
        assert_eq!(auth, HelloAuth { key_id: "identity-1".into(), public_key: VECTOR_PUB.into(), signature: VECTOR_SIG.into(), ts: VECTOR_TS, nonce: VECTOR_NONCE.into(), session: None });
        // Absent and null mean no credential; frames without one parse unchanged.
        assert!(parse_hello(&json!({"role":"host","deviceId":"dsh-a","room":"Home"})).unwrap().auth.is_none());
        assert!(parse_hello(&json!({"role":"host","deviceId":"dsh-a","room":"Home","auth":null})).unwrap().auth.is_none());

        let refuse = |auth: Value, message: &str| {
            let err = parse_hello(&json!({"role":"host","deviceId":"dsh-a","room":"Home","auth": auth})).err().expect("refused");
            assert_eq!(err.code, ErrorCode::BadMessage, "{message}");
            assert_eq!(err.message, message);
        };
        refuse(json!("sig"), "hello.auth must be an object");
        refuse(json!([]), "hello.auth must be an object");
        refuse(json!({}), "hello.auth.keyId must be a string");
        let with = |key: &str, value: Value| { let mut a = vector_auth().as_object().unwrap().clone(); a.insert(key.into(), value); Value::Object(a) };
        refuse(with("keyId", json!("")), "hello.auth.keyId must be 1 to 64 printable characters");
        refuse(with("keyId", json!("x".repeat(65))), "hello.auth.keyId must be 1 to 64 printable characters");
        refuse(with("keyId", json!("a\u{7f}")), "hello.auth.keyId must be 1 to 64 printable characters");
        refuse(with("pub", json!("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")), "hello.auth.pub must be unpadded base64url of a 32-byte Ed25519 public key");
        // Padded standard base64 of the right key is still refused: one canonical encoding.
        refuse(with("pub", json!("11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=")), "hello.auth.pub must be unpadded base64url of a 32-byte Ed25519 public key");
        refuse(with("sig", json!("11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo")), "hello.auth.sig must be unpadded base64url of a 64-byte Ed25519 signature");
        refuse(with("nonce", json!("AAAA")), "hello.auth.nonce must be unpadded base64url of 32 bytes");
        refuse(with("ts", json!(-1)), "hello.auth.ts must be a non-negative integer (ms since the epoch)");
        refuse(with("ts", json!("1700000000000")), "hello.auth.ts must be a non-negative integer (ms since the epoch)");
        // Unknown members are ignored like elsewhere on the hello.
        let mut extra = vector_auth();
        extra["later"] = json!(1);
        assert!(parse_hello(&json!({"t":"hello","role":"both","deviceId":"d","room":"r","auth": extra})).is_ok());
        // `session` is optional (absent and null alike); present, it is a 43-character base64url
        // token, refused for its sender as a malformed frame like the other members.
        let mut with_session = vector_auth();
        with_session["session"] = json!(VECTOR_SESSION);
        let auth = parse_hello(&json!({"role":"host","deviceId":"dsh-a","room":"Home","auth": with_session})).unwrap().auth.unwrap();
        assert_eq!(auth.session.as_deref(), Some(VECTOR_SESSION));
        let mut nulled = vector_auth();
        nulled["session"] = Value::Null;
        assert!(parse_hello(&json!({"role":"host","deviceId":"dsh-a","room":"Home","auth": nulled})).unwrap().auth.unwrap().session.is_none());
        refuse(with("session", json!("short")), "hello.auth.session must be unpadded base64url of 32 bytes");
        refuse(with("session", json!(format!("{}=", VECTOR_SESSION))), "hello.auth.session must be unpadded base64url of 32 bytes");
        refuse(with("session", json!(7)), "hello.auth.session must be a string");
        // A member this Hub does not read is ignored: the hello keeps its statement.
        let mut certed = vector_auth();
        certed["cert"] = json!("MIIBszCCAVmgAwIBAgIU");
        let auth = parse_hello(&json!({"role":"host","deviceId":"dsh-a","room":"Home","auth": certed})).unwrap().auth.unwrap();
        assert!(auth.session.is_none());
    }

    #[test]
    fn hello_auth_timestamp_window_is_five_minutes_either_way() {
        let now = 1_700_000_000_000;
        assert!(hello_auth_ts_fresh(now, now));
        assert!(hello_auth_ts_fresh(now + HELLO_AUTH_MAX_SKEW_MS, now));
        assert!(hello_auth_ts_fresh(now - HELLO_AUTH_MAX_SKEW_MS, now));
        assert!(!hello_auth_ts_fresh(now + HELLO_AUTH_MAX_SKEW_MS + 1, now));
        assert!(!hello_auth_ts_fresh(now - HELLO_AUTH_MAX_SKEW_MS - 1, now));
        assert_eq!(HELLO_AUTH_MAX_SKEW_MS, 300_000);
    }

    #[test]
    fn base64url_raw_lengths() {
        for bytes in [1usize, 2, 3, 30, 32, 33, 64] {
            let text = "A".repeat(bytes.div_ceil(3) * 4 - (3 - bytes % 3) % 4);
            assert!(is_base64url_raw(&text, bytes), "{bytes} bytes");
            assert!(!is_base64url_raw(&format!("{text}="), bytes), "padding is refused");
            assert!(!is_base64url_raw(&text.replace('A', "+"), bytes), "standard alphabet is refused");
        }
    }

    #[test]
    fn error_codes_round_trip_and_the_refusal_frames_have_the_fixed_shapes() {
        for (text, code) in [("bad_message", ErrorCode::BadMessage), ("already_hello", ErrorCode::AlreadyHello), ("no_hello", ErrorCode::NoHello), ("room_required", ErrorCode::RoomRequired), ("unauthorized", ErrorCode::Unauthorized)] {
            assert_eq!((ErrorCode::parse(text), code.as_str()), (code, text), "{text}");
        }
        assert_eq!(ErrorCode::parse("something.else"), ErrorCode::BadMessage, "an unknown code reads as bad_message");
        assert_eq!(HubError::unauthorized("x").to_frame(), json!({"t":"error","code":"unauthorized","message":"x"}));
        assert_eq!(HubError::no_hello().to_frame(), json!({"t":"error","code":"no_hello","message":"send hello before any other frame"}));
    }

    #[test]
    fn hello_caps_are_validated_and_kept_when_unknown() {
        let hello = |caps: Value| json!({"t":"hello","role":"ctrl","deviceId":"d1","room":"r1","caps":caps});
        // Absent and null are empty: the key is never required.
        assert!(parse_hello(&json!({"role":"ctrl","deviceId":"d1","room":"r1"})).unwrap().caps.is_empty());
        assert!(parse_hello(&hello(json!(null))).unwrap().caps.is_empty());
        // Unknown strings pass through unchanged: the receiver decides what it knows.
        assert_eq!(parse_hello(&hello(json!(["drc.pagetunnel.v0", "future.cap-2"]))).unwrap().caps, vec!["drc.pagetunnel.v0", "future.cap-2"]);
        // Eight items of 24 characters are the limit.
        let eight: Vec<String> = (0..CAPS_MAX).map(|i| format!("{i:024}")).collect();
        assert_eq!(parse_hello(&hello(json!(eight))).unwrap().caps.len(), CAPS_MAX);
        let too_many: Vec<String> = (0..=CAPS_MAX).map(|i| format!("c{i}")).collect();
        assert_eq!(parse_hello(&hello(json!(too_many))).unwrap_err().message, "hello.caps must list at most 8 capabilities");
        assert!(parse_hello(&hello(json!(["a".repeat(CAP_MAX_CHARS + 1)]))).is_err(), "25 characters");
        for bad in ["", "DRC.pagetunnel.v0", "drc page", "drc_page", "drc/page", "drc:page", "drc\tpage"] {
            assert_eq!(parse_hello(&hello(json!([bad]))).unwrap_err().message, "hello.caps items must match ^[a-z0-9.-]{1,24}$", "{bad:?}");
        }
        assert!(parse_hello(&hello(json!(["drc.pagetunnel.v0", "drc.pagetunnel.v0"]))).is_err(), "duplicates");
        assert!(parse_hello(&hello(json!("drc.pagetunnel.v0"))).is_err(), "not an array");
        assert!(parse_hello(&hello(json!([7]))).is_err(), "not strings");
        assert_eq!(parse_caps(&hello(json!([]))).unwrap(), Vec::<String>::new());
        assert_eq!(parse_hello(&hello(json!(["DRC"]))).unwrap_err().message, "hello.caps items must match ^[a-z0-9.-]{1,24}$");
        assert_eq!(parse_hello(&hello(json!("drc.pagetunnel.v0"))).unwrap_err().message, "hello.caps must be an array of at most 8 capability strings");
        assert_eq!(parse_hello(&hello(json!(["a", "a"]))).unwrap_err().message, "hello.caps items must be unique");
    }

    #[test]
    fn the_heartbeat_and_the_error_frame_have_the_fixed_shapes() {
        assert_eq!(ping_frame(), json!({"t":"ping"}));
        assert_eq!(pong_frame(), json!({"t":"pong"}));
        assert_eq!(welcome_frame(7), json!({"t":"welcome","connId":7}));
        assert_eq!(str_field(&json!({"name":"n"}), "name"), Some("n"));
        assert_eq!(str_field(&json!({"name":7}), "name"), None);
    }
}
