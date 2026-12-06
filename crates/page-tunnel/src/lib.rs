//! page-tunnel/0 codec (protocol/page-tunnel-v0.md): frames, header JSON, stream credit.
//!
//! The Hub relays the official DSH web page to a browser over one outbound WebSocket per
//! machine (the gate). Every binary message on that tunnel is one [`Frame`] in the layout of
//! the contract's "Binary frame format" section; this crate is the one encoder and decoder
//! both sides share, so neither can drift from the other.
//!
//! - [`frame`]: [`Frame`], [`FrameType`], [`StreamId`], [`encode`], [`decode`],
//!   [`decode_with_limits`], [`peek`] and the refusals [`DecodeError`]. A WebSocket message
//!   larger than one frame travels as `data-more` pieces closed by one `data` frame (2026-12-07).
//! - [`payload`]: the JSON of `open`, `head` and `close` ([`OpenRequest`],
//!   [`ResponseHead`], [`CloseReason`], [`CloseCode`]).
//! - [`credit`]: the flow-control accounting of one stream direction ([`Credit`]).
//! - [`limits`]: the byte limits of a tunnel ([`Limits`]).
//! - [`connection`]: the `machine` and `tunnel-ready` text frames ([`ConnectionMessage`]).
//! - [`join`]: the matching code of a join ([`match_code`]), which binds the ticket and the
//!   device key that took it.
//! - [`vectors`]: the golden frames under `vectors/`, loaded by path for the tests of this
//!   crate, the Hub and the gate.
//!
//! Decoding is total: `decode` answers every malformed input with a [`DecodeError`] and never
//! panics. Encoding is infallible: a stream id of 0 exists only on ping and pong ([`StreamId`]
//! is non-zero), so a `Frame` always encodes and `decode(encode(frame))` is the frame.

pub mod connection;
pub mod credit;
pub mod frame;
pub mod join;
pub mod limits;
pub mod payload;
pub mod vectors;

pub use connection::{CAPABILITY, ConnectionMessage};
pub use credit::{Credit, CreditError};
pub use join::{match_code, ticket_hash, MATCH_CODE_LABEL};
pub use frame::{DecodeError, Frame, FrameType, HEADER_BYTES, StreamId, TEXT_BIT, decode, decode_with_limits, encode, peek};
pub use limits::Limits;
pub use payload::{CloseCode, CloseReason, Headers, OpenRequest, ResponseHead, header_values};

/// The contract's name and version (contract: title and "Changes").
pub const VERSION: &str = "page-tunnel/0";

/// Flow control: each side starts a stream with 1 MiB of credit (contract: "Streams").
pub const DEFAULT_INITIAL_CREDIT: u32 = 1 << 20;

/// At most 256 concurrent streams per tunnel (contract: "Streams", `maxStreams`).
pub const DEFAULT_MAX_STREAMS: u32 = 256;

/// The header JSON of an `open` or `head` is at most 64 KiB (contract: "Streams",
/// `maxHeaderBytes`).
pub const DEFAULT_MAX_HEADER_BYTES: u32 = 64 * 1024;

/// One `data` frame is at most 1 MiB (contract: "Streams", `maxDataBytes`).
pub const DEFAULT_MAX_DATA_BYTES: u32 = 1 << 20;

/// The most bytes one WebSocket message may take, pieces joined: the gates' own reader cap for a
/// message from DSH, which the Hub announces as `maxMessageBytes` (contract: "Streams", 2026-12-07).
pub const DEFAULT_MAX_MESSAGE_BYTES: u32 = 16 << 20;

/// A `ping` every 15 seconds; a `pong` must come back within two of them (contract:
/// "Connection", `heartbeatMs`).
pub const DEFAULT_HEARTBEAT_MS: u32 = 15_000;
