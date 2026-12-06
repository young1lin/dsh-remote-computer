//! page-tunnel/0 on the Hub (`protocol/page-tunnel-v0.md`, record
//! `docs/implement/hub-tunnel-v0-2026-12-03.md`): the `/tunnel` WebSocket a machine's gate dials,
//! the machine registry, and the path routing that turns a browser request under
//! `/m/<machine-id>/` into a stream of that machine's tunnel (the final plan of 2026-12-03:
//! routing is by path on the Hub's own origin, so it works on an IP address without a domain).
//!
//! - [`frames`]: the page-tunnel items the Hub uses, imported in one place.
//! - [`TunnelConfig`], [`TunnelState`]: the limits and heartbeat every `tunnel-ready` announces.
//! - [`machine_of_path`]: what a relayed path names (the machine id and the path DSH gets).
//! - [`registry::Tunnels`]: the machines (id, name, capabilities, online, last seen, the gate's
//!   sender), every live stream with the browser session that opened it, and the in-memory
//!   grants of a Hub without PostgreSQL. It lives in [`crate::hub::Hub`] so a session the
//!   account store ends also closes its relayed streams.
//! - [`socket`]: the connection task of one gate (the standard hello through the `/ws`
//!   admission, the `machine` announcement, `tunnel-ready`, the heartbeat, the frame demux).
//! - [`relay`]: the browser side (session, grant, online; HTTP bodies and WebSocket upgrades
//!   as streams; credit in both directions).
//!
//! Every frame a gate sends is untrusted input: a frame that does not decode, names a stream the
//! Hub did not open, or breaks a limit closes the stream or the tunnel, never the Hub.

pub mod enter;
pub mod frames;

pub use enter::MACHINE_COOKIE_NAME;
pub mod registry;
pub mod relay;
pub mod socket;

use std::time::Duration;

use serde_json::Value;

pub use page_tunnel::{CAPABILITY, ConnectionMessage, DEFAULT_HEARTBEAT_MS, DEFAULT_INITIAL_CREDIT, DEFAULT_MAX_DATA_BYTES, DEFAULT_MAX_HEADER_BYTES, DEFAULT_MAX_MESSAGE_BYTES, DEFAULT_MAX_STREAMS};
pub use registry::{CLOSE_ACCESS_EXPIRED, CLOSE_MACHINE_REVOKED, CLOSE_SIGN_IN_ENDED, GateSender, Inbound, MachineHandle, MachineInfo, OpenError, SendCredit, StreamEnds, StreamEvent, StreamHandle, StreamKind, StreamOwner, StreamOver, ToGate, Tunnels};
pub use relay::CLOSE_MESSAGE_OVER_LIMIT;

/// The path prefix of every machine's page: a browser reaches the machine `m1` at
/// `<public origin>/m/m1/`.
pub const MACHINE_PATH_PREFIX: &str = "/m/";

/// The limits and heartbeat of every tunnel: the numbers `tunnel-ready` announces, plus two
/// Hub-side timeouts. The defaults are the contract's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TunnelConfig {
    /// The heartbeat interval: the Hub sends a ping every interval and wants a pong within two.
    pub heartbeat: Duration,
    /// Concurrent streams per tunnel; a request past it is refused `machine_busy`.
    pub max_streams: u32,
    /// The largest `open` / `head` payload.
    pub max_header_bytes: u32,
    /// The largest `data` payload, and the largest `data-more` piece.
    pub max_data_bytes: u32,
    /// The most one WebSocket message may take, its `data-more` pieces joined (the contract of
    /// 2026-12-07). Announced as `maxMessageBytes`: a gate may send pieces only to a Hub that
    /// announced it, and the Hub closes a stream whose message passes it with `limit`. The
    /// default is the gates' own reader cap for a message from DSH.
    pub max_message_bytes: u32,
    /// The credit each stream starts with, in both directions.
    pub initial_credit: u32,
    /// How long a stream may wait for the gate's `head` before the browser gets 504.
    pub head_timeout: Duration,
    /// How long an enter ticket (`/api/v0/machines/<id>/enter`) may be redeemed after it was
    /// issued; one use only.
    pub ticket_ttl: Duration,
    /// The longest a machine cookie lasts, whatever the Hub session it names (Q3 of the
    /// 2026-12-04 flow review): the shorter of the two ends it.
    pub machine_cookie_ttl: Duration,
}

impl Default for TunnelConfig {
    fn default() -> Self {
        TunnelConfig {
            heartbeat: Duration::from_millis(DEFAULT_HEARTBEAT_MS as u64),
            max_streams: DEFAULT_MAX_STREAMS,
            max_header_bytes: DEFAULT_MAX_HEADER_BYTES,
            max_data_bytes: DEFAULT_MAX_DATA_BYTES,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            initial_credit: DEFAULT_INITIAL_CREDIT,
            head_timeout: Duration::from_secs(120),
            ticket_ttl: enter::DEFAULT_TICKET_TTL,
            machine_cookie_ttl: enter::DEFAULT_MACHINE_COOKIE_TTL,
        }
    }
}

impl TunnelConfig {
    /// The payload limits of the frames the gate may send.
    pub fn limits(&self) -> page_tunnel::Limits {
        page_tunnel::Limits::new(self.max_header_bytes, self.max_data_bytes)
    }

    /// The `tunnel-ready` frame of these settings. It carries `maxMessageBytes`: the field's
    /// presence is the negotiation of the message pieces (the contract of 2026-12-07). A Hub
    /// that predates them sends none, and a gate that reads none never sends a `data-more`.
    pub fn tunnel_ready(&self) -> ConnectionMessage {
        ConnectionMessage::TunnelReady {
            heartbeat_ms: self.heartbeat.as_millis().try_into().unwrap_or(u32::MAX),
            max_streams: self.max_streams,
            max_header_bytes: self.max_header_bytes,
            max_data_bytes: self.max_data_bytes,
            max_message_bytes: Some(self.max_message_bytes),
        }
    }

    /// The most a gate may put in one WebSocket message: the largest data frame, a little
    /// margin for oversized frames the Hub must still read to answer `close` `limit`.
    pub fn socket_message_limit(&self) -> usize {
        self.max_data_bytes as usize * 2 + 1024
    }

    /// The write buffer a browser's relayed WebSocket needs: the Hub writes one reassembled
    /// message (at most `max_message_bytes`) in one go, beside a frame that may still be
    /// queued and the frame's own header, and tungstenite refuses a write that does not fit
    /// (`WriteBufferFull`). The browser's own messages stay bounded by one data frame.
    pub fn browser_write_buffer_size(&self) -> usize {
        self.max_message_bytes as usize + 2 * self.max_data_bytes as usize + 1024
    }
}

/// The relay side of the router: the limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelState {
    pub config: TunnelConfig,
}

impl Default for TunnelState {
    fn default() -> Self {
        TunnelState { config: TunnelConfig::default() }
    }
}

/// What a relayed path names: the machine id segment after `/m/` (as written, percent-encoded)
/// and the path DSH gets (everything from the slash after it, `/` included; `None` when the
/// path is `/m/<id>` with no slash, which the relay answers 308). The segment is taken as the
/// URI spells it (the caller decodes it), so `%2F` in a machine id is not a separator and
/// `/m/<id>/../x`, `/m/<id>/%2e%2e/x` and `/m/<id>/api/v0/x` all name the machine's own paths
/// and reach DSH as such: the Hub's API lives outside `/m/` and nothing under it is the Hub's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MachinePath<'a> {
    /// The machine id as the URI spells it.
    pub segment: &'a str,
    /// The path for DSH (`None` for `/m/<id>` with no slash).
    pub rest: Option<&'a str>,
}

/// Parse a request path against [`MACHINE_PATH_PREFIX`]: `Some` when it is under `/m/`.
pub fn machine_of_path(path: &str) -> Option<MachinePath<'_>> {
    let after = path.strip_prefix(MACHINE_PATH_PREFIX)?;
    let (segment, rest) = after.split_once('/').map_or((after, None), |(segment, rest)| (segment, Some(rest)));
    (!segment.is_empty()).then_some(MachinePath { segment, rest: rest.map(|_| &path[MACHINE_PATH_PREFIX.len() + segment.len()..]) })
}

/// Decode a machine id segment the way [`enter::encode_path_segment`] wrote it: `%XX`
/// sequences decoded, UTF-8 required; a segment with no escape is itself.
pub fn decode_path_segment(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    if !bytes.contains(&b'%') {
        return Some(segment.to_owned());
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let high = (bytes[index + 1] as char).to_digit(16)?;
                let low = (bytes[index + 2] as char).to_digit(16)?;
                out.push((high * 16 + low) as u8);
                index += 3;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The value a free-form `capabilities` object may take at most, in bytes as JSON.
pub const MAX_CAPABILITIES_BYTES: usize = 16 * 1024;

/// Whether a `machine` frame's `capabilities` is small enough to keep in memory and list.
pub fn capabilities_fit(capabilities: &Value) -> bool {
    serde_json::to_vec(capabilities).map_or(false, |bytes| bytes.len() <= MAX_CAPABILITIES_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_path_is_the_segment_under_m_and_the_rest_for_dsh() {
        let page = machine_of_path("/m/m1/").unwrap();
        assert_eq!((page.segment, page.rest), ("m1", Some("/")));
        let echo = machine_of_path("/m/m1/api/echo?x=1").unwrap();
        assert_eq!((echo.segment, echo.rest), ("m1", Some("/api/echo?x=1")));
        // A machine id with a dot or an escaped character is one segment.
        let dotted = machine_of_path("/m/lead-1.pc/api").unwrap();
        assert_eq!((dotted.segment, dotted.rest), ("lead-1.pc", Some("/api")));
        let escaped = machine_of_path("/m/lead%2F1%20pc/x").unwrap();
        assert_eq!((escaped.segment, escaped.rest), ("lead%2F1%20pc", Some("/x")));
        assert_eq!(decode_path_segment("lead%2F1%20pc").as_deref(), Some("lead/1 pc"));
        assert_eq!(decode_path_segment("m1").as_deref(), Some("m1"));
        assert_eq!(decode_path_segment("%zz"), None, "a bad escape is not a machine id");
        assert_eq!(decode_path_segment("%ff"), None, "not UTF-8");
    }

    #[test]
    fn a_machine_path_without_the_slash_is_the_redirect_and_nothing_under_m_is_the_hub() {
        let bare = machine_of_path("/m/m1").unwrap();
        assert_eq!((bare.segment, bare.rest), ("m1", None));
        // Path tricks are DSH's paths under the machine, never the Hub's API (R5 of the local
        // simulation): the Hub's API lives outside /m/.
        for path in ["/m/m1/../api/v0/whoami", "/m/m1/%2e%2e/api/v0/whoami", "/m/m1/api/v0/login", "/m/m1/healthz", "/m/m1/ws"] {
            let parsed = machine_of_path(path).unwrap_or_else(|| panic!("{path} is under /m/"));
            assert_eq!(parsed.segment, "m1", "{path}");
            assert!(parsed.rest.unwrap().starts_with('/'), "{path}");
        }
        for path in ["/", "/m", "/m/", "/api/v0/machines", "/mm1/", "/m1/", "/machines/m1/"] {
            assert!(machine_of_path(path).is_none(), "{path}");
        }
        assert!(machine_of_path("/m//x").is_none(), "an empty segment names no machine");
    }

    #[test]
    fn the_defaults_are_the_contract() {
        let config = TunnelConfig::default();
        assert_eq!(config.heartbeat, Duration::from_secs(15));
        assert_eq!(config.max_message_bytes, DEFAULT_MAX_MESSAGE_BYTES, "the gates' own reader cap for a message from DSH");
        assert_eq!(serde_json::to_value(config.tunnel_ready()).unwrap(), serde_json::json!({ "t": "tunnel-ready", "heartbeatMs": 15000, "maxStreams": 256, "maxHeaderBytes": 65536, "maxDataBytes": 1048576, "maxMessageBytes": 16777216 }));
        // The field is the negotiation (the contract of 2026-12-07): it is always announced, and
        // the Hub's own reader of a ready frame still parses the older shape without it.
        assert_eq!(config.tunnel_ready().max_message_bytes(), Some(DEFAULT_MAX_MESSAGE_BYTES));
        assert_eq!(ConnectionMessage::tunnel_ready().max_message_bytes(), None, "the shape a Hub before the pieces sent");
        assert_eq!(config.limits(), page_tunnel::Limits::DEFAULT);
        assert_eq!(config.browser_write_buffer_size(), DEFAULT_MAX_MESSAGE_BYTES as usize + 2 * DEFAULT_MAX_DATA_BYTES as usize + 1024);
        assert_eq!(config.socket_message_limit(), 2 * DEFAULT_MAX_DATA_BYTES as usize + 1024);
        assert_eq!(TunnelState::default(), TunnelState { config: TunnelConfig::default() });
    }
}
