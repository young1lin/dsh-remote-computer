//! The JSON payloads of `open`, `head` and `close` (contract: "Binary frame format",
//! the payload table).
//!
//! Every field the contract names is required on the wire. A decoder ignores fields it does
//! not know, as the Hub does for the JSON frames of a connection, so a later optional field is not
//! a breaking change; a missing or mis-typed field is.

use serde::{Deserialize, Serialize};

/// The headers of an `open` or a `head`, in wire order: `[["name","value"],...]`. One
/// name may repeat (contract: "Binary frame format").
pub type Headers = Vec<(String, String)>;

/// The `open` payload: one request the browser made, as the Hub hands it to the gate
/// (contract: "Binary frame format").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRequest {
    /// The method as the browser sent it (`GET`, `POST`, ...).
    pub method: String,
    /// Path and query only (`/api/x?y=1`), never an absolute URL; there is no body here.
    pub path: String,
    /// The request headers in order. A WebSocket upgrade is an `open` carrying the header
    /// `upgrade: websocket` (contract: "Streams").
    pub headers: Headers,
}

/// The `head` payload: the status and headers of the gate's answer (contract: "Binary frame
/// format"); `status` is 101 for a WebSocket upgrade.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseHead {
    /// The HTTP status as the gate saw it from DSH.
    pub status: u16,
    /// The response headers in order; the gate has already dropped `set-cookie`.
    pub headers: Headers,
}

/// Why a stream is closed (contract: "Binary frame format", the `close` payload).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseCode {
    /// The device lost its grant: every live stream of that device ends (contract: "What the
    /// Hub checks").
    Revoked,
    /// The browser side went away or the request was cancelled.
    Aborted,
    /// A limit of the tunnel was exceeded: streams, header bytes or data bytes (contract:
    /// "Streams").
    Limit,
    /// The gate's request to DSH failed.
    UpstreamError,
}

impl CloseCode {
    /// Every code, in the contract's order.
    pub const ALL: [CloseCode; 4] = [CloseCode::Revoked, CloseCode::Aborted, CloseCode::Limit, CloseCode::UpstreamError];

    /// The wire string of the code.
    pub const fn as_str(self) -> &'static str {
        match self {
            CloseCode::Revoked => "revoked",
            CloseCode::Aborted => "aborted",
            CloseCode::Limit => "limit",
            CloseCode::UpstreamError => "upstream_error",
        }
    }
}

/// The `close` payload (contract: "Binary frame format").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseReason {
    /// Why the stream ended.
    pub code: CloseCode,
    /// A short human-readable explanation; never a secret.
    pub message: String,
}

impl CloseReason {
    /// A reason made of `code` and `message` (contract: "Binary frame format").
    pub fn new(code: CloseCode, message: impl Into<String>) -> CloseReason {
        CloseReason { code, message: message.into() }
    }
}

/// The values of every header named `name`, in order, compared case-insensitively like HTTP
/// field names (contract: "Streams", the headers the gate rewrites and the Hub drops).
pub fn header_values<'a>(headers: &'a [(String, String)], name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    headers.iter().filter(move |(field, _)| field.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_payload_is_the_contract_shape_with_ordered_pairs() {
        let request = OpenRequest {
            method: "GET".into(),
            path: "/api/x?y=1".into(),
            headers: vec![("host".into(), "m1.localhost".into()), ("accept".into(), "text/html".into()), ("accept".into(), "*/*".into())],
        };
        let json = serde_json::to_string(&request).unwrap();
        assert_eq!(json, r#"{"method":"GET","path":"/api/x?y=1","headers":[["host","m1.localhost"],["accept","text/html"],["accept","*/*"]]}"#);
        assert_eq!(serde_json::from_str::<OpenRequest>(&json).unwrap(), request);
    }

    #[test]
    fn every_field_is_required_and_mis_shaped_headers_are_refused() {
        for bad in [
            r#"{"method":"GET","path":"/"}"#,
            r#"{"method":"GET","headers":[]}"#,
            r#"{"path":"/","headers":[]}"#,
            r#"{"method":"GET","path":"/","headers":[{"name":"a","value":"b"}]}"#,
            r#"{"method":"GET","path":"/","headers":[["a"]]}"#,
            r#"{"method":"GET","path":"/","headers":[["a","b","c"]]}"#,
            r#"{"method":"GET","path":"/","headers":{"a":"b"}}"#,
            r#"{"method":1,"path":"/","headers":[]}"#,
        ] {
            assert!(serde_json::from_str::<OpenRequest>(bad).is_err(), "{bad}");
        }
        assert!(serde_json::from_str::<ResponseHead>(r#"{"headers":[]}"#).is_err(), "status is required");
        assert!(serde_json::from_str::<ResponseHead>(r#"{"status":65536,"headers":[]}"#).is_err(), "status is a u16");
        assert!(serde_json::from_str::<ResponseHead>(r#"{"status":-1,"headers":[]}"#).is_err(), "status is a u16");
        assert!(serde_json::from_str::<ResponseHead>(r#"{"status":200.5,"headers":[]}"#).is_err(), "status is a u16");
        assert!(serde_json::from_str::<CloseReason>(r#"{"code":"revoked"}"#).is_err(), "message is required");
        assert!(serde_json::from_str::<CloseReason>(r#"{"code":"nope","message":""}"#).is_err(), "the code set is closed");
        assert!(serde_json::from_str::<CloseReason>(r#"{"code":"Limit","message":""}"#).is_err(), "codes are lower-case snake_case");
    }

    #[test]
    fn unknown_fields_are_ignored_so_a_later_optional_field_is_compatible() {
        let request: OpenRequest = serde_json::from_str(r#"{"method":"GET","path":"/","headers":[],"future":true}"#).unwrap();
        assert_eq!(request.headers, Vec::new());
        let reason: CloseReason = serde_json::from_str(r#"{"code":"limit","message":"x","extra":{"a":1}}"#).unwrap();
        assert_eq!(reason.code, CloseCode::Limit);
    }

    #[test]
    fn close_codes_round_trip_through_their_wire_strings() {
        for code in CloseCode::ALL {
            assert_eq!(serde_json::to_string(&code).unwrap(), format!("\"{}\"", code.as_str()));
            assert_eq!(serde_json::from_str::<CloseCode>(&format!("\"{}\"", code.as_str())).unwrap(), code);
        }
        let reason = CloseReason::new(CloseCode::UpstreamError, "ECONNRESET");
        assert_eq!(serde_json::to_string(&reason).unwrap(), r#"{"code":"upstream_error","message":"ECONNRESET"}"#);
    }

    #[test]
    fn header_values_are_case_insensitive_and_keep_repeats_in_order() {
        let headers: Headers = vec![("Host".into(), "a".into()), ("accept".into(), "1".into()), ("Accept".into(), "2".into()), ("cookie".into(), "c".into())];
        let values: Vec<&str> = header_values(&headers, "accept").collect();
        assert_eq!(values, ["1", "2"]);
        assert_eq!(header_values(&headers, "HOST").collect::<Vec<_>>(), ["a"]);
        assert_eq!(header_values(&headers, "set-cookie").count(), 0);
        let empty: Headers = Vec::new();
        assert_eq!(header_values(&empty, "a").count(), 0);
    }
}
