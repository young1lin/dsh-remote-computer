//! The binary frame: one type byte, the stream id, the payload (contract: "Binary frame
//! format"), with [`encode`], [`decode`] and the refusal [`DecodeError`].
//!
//! `decode` validates every byte and never panics: a short input, an unknown type byte, a
//! wrong payload length, a stream id of 0 outside ping and pong, non-UTF-8 or malformed JSON
//! and a close code outside the contract's set are each a `DecodeError`. The checks run in a
//! fixed order (length, type byte, limits when asked for, fixed payload length, stream id,
//! UTF-8, JSON), so a frame with several faults always reports the same one.

use std::fmt;
use std::num::NonZeroU32;
use std::str::from_utf8;

use bytes::{BufMut, Bytes, BytesMut};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::limits::Limits;
use crate::payload::{CloseReason, OpenRequest, ResponseHead};

/// Bytes before the payload: one type byte and the four-byte stream id (contract: "Binary
/// frame format").
pub const HEADER_BYTES: usize = 5;

/// Bit 7 of the type byte: on a `data` frame it marks a text WebSocket message and its absence
/// a binary one; on any other type byte it makes the frame an unknown type (contract: "Binary
/// frame format").
pub const TEXT_BIT: u8 = 0x80;

/// The nine frame types in wire order (contract: "Binary frame format", the type table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
// The wire name of the vectors file is `as_str`: kebab-case, so that `DataMore` serializes as
// "data-more" (every other type is one word, where kebab-case and lower-case agree).
#[serde(rename_all = "kebab-case")]
#[repr(u8)]
pub enum FrameType {
    /// 1, Hub -> gate: one request.
    Open = 1,
    /// 2, gate -> Hub: the answer's status and headers.
    Head = 2,
    /// 3, both: body bytes, one WebSocket message, or the last piece of one.
    Data = 3,
    /// 4, both: the sender finished this direction.
    End = 4,
    /// 5, both: the stream is gone in both directions.
    Close = 5,
    /// 6, both: more bytes the peer may send.
    Credit = 6,
    /// 7, both: the heartbeat.
    Ping = 7,
    /// 8, both: the heartbeat's answer.
    Pong = 8,
    /// 9, gate -> Hub: a piece of a WebSocket message whose remaining pieces follow (2026-12-07).
    DataMore = 9,
}

impl FrameType {
    /// Every type, in wire order.
    pub const ALL: [FrameType; 9] =
        [FrameType::Open, FrameType::Head, FrameType::Data, FrameType::End, FrameType::Close, FrameType::Credit, FrameType::Ping, FrameType::Pong, FrameType::DataMore];

    /// The lower-case name of the type, as the vectors file spells it.
    pub const fn as_str(self) -> &'static str {
        match self {
            FrameType::Open => "open",
            FrameType::Head => "head",
            FrameType::Data => "data",
            FrameType::End => "end",
            FrameType::Close => "close",
            FrameType::Credit => "credit",
            FrameType::Ping => "ping",
            FrameType::Pong => "pong",
            FrameType::DataMore => "data-more",
        }
    }

    /// The type byte of a frame of this type (without the text bit).
    pub const fn wire_byte(self) -> u8 {
        self as u8
    }

    /// What a type byte names: the type and, for `data`, whether the text bit is set. The
    /// text bit is only legal on `data`; every other byte is `None` (contract: "Binary frame
    /// format"). `data-more` carries no text bit: the kind of the message is the final `data`
    /// frame's.
    pub const fn from_wire_byte(byte: u8) -> Option<(FrameType, bool)> {
        match byte {
            1 => Some((FrameType::Open, false)),
            2 => Some((FrameType::Head, false)),
            3 => Some((FrameType::Data, false)),
            0x83 => Some((FrameType::Data, true)),
            4 => Some((FrameType::End, false)),
            5 => Some((FrameType::Close, false)),
            6 => Some((FrameType::Credit, false)),
            7 => Some((FrameType::Ping, false)),
            8 => Some((FrameType::Pong, false)),
            9 => Some((FrameType::DataMore, false)),
            _ => None,
        }
    }
}

impl fmt::Display for FrameType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A non-zero stream id (contract: "Binary frame format": a u32, 0 only for ping and pong).
///
/// `Frame::Ping` and `Frame::Pong` have no stream id, so a non-zero id is the only kind a
/// frame can carry and [`encode`] is total.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StreamId(NonZeroU32);

impl StreamId {
    /// `Some` for 1..=u32::MAX, `None` for 0.
    pub const fn new(id: u32) -> Option<StreamId> {
        match NonZeroU32::new(id) {
            Some(id) => Some(StreamId(id)),
            None => None,
        }
    }

    /// The wire value, 1..=u32::MAX.
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl From<StreamId> for u32 {
    fn from(id: StreamId) -> u32 {
        id.get()
    }
}

impl fmt::Display for StreamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.get().fmt(f)
    }
}

/// One frame of the tunnel (contract: "Binary frame format").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// Type 1, Hub -> gate: the request the browser made; its body follows as `data`
    /// frames (contract: "Streams").
    Open { stream: StreamId, request: OpenRequest },
    /// Type 2, gate -> Hub: the answer's status and headers (contract: "Streams").
    Head { stream: StreamId, head: ResponseHead },
    /// Type 3, both: request body, response chunk, one WebSocket message, or the last piece of
    /// one; `text` is the type bit (contract: "Binary frame format").
    Data { stream: StreamId, text: bool, payload: Bytes },
    /// Type 4, both: the sender finished this direction (contract: "Streams").
    End { stream: StreamId },
    /// Type 5, both: the stream is gone in both directions (contract: "Streams").
    Close { stream: StreamId, reason: CloseReason },
    /// Type 6, both: `bytes` more the peer may send on this stream (contract: "Streams",
    /// flow control).
    Credit { stream: StreamId, bytes: u32 },
    /// Type 9, gate -> Hub: a piece of a WebSocket message whose remaining pieces follow in
    /// `data-more` frames and end with a `data` frame; it takes credit like `data` (contract:
    /// "Binary frame format", 2026-12-07).
    DataMore { stream: StreamId, payload: Bytes },
    /// Type 7, both, empty payload: the heartbeat (contract: "Connection").
    Ping,
    /// Type 8, both, empty payload: the heartbeat's answer (contract: "Connection").
    Pong,
}

impl Frame {
    /// The frame's type (contract: "Binary frame format").
    pub fn ty(&self) -> FrameType {
        match self {
            Frame::Open { .. } => FrameType::Open,
            Frame::Head { .. } => FrameType::Head,
            Frame::Data { .. } => FrameType::Data,
            Frame::DataMore { .. } => FrameType::DataMore,
            Frame::End { .. } => FrameType::End,
            Frame::Close { .. } => FrameType::Close,
            Frame::Credit { .. } => FrameType::Credit,
            Frame::Ping => FrameType::Ping,
            Frame::Pong => FrameType::Pong,
        }
    }

    /// The stream the frame belongs to; `None` for ping and pong (contract: "Binary frame
    /// format").
    pub fn stream(&self) -> Option<StreamId> {
        match self {
            Frame::Open { stream, .. }
            | Frame::Head { stream, .. }
            | Frame::Data { stream, .. }
            | Frame::DataMore { stream, .. }
            | Frame::End { stream }
            | Frame::Close { stream, .. }
            | Frame::Credit { stream, .. } => Some(*stream),
            Frame::Ping | Frame::Pong => None,
        }
    }
}

/// Why [`decode`] refused a frame. Every variant is a protocol error the receiver acts on
/// (close the stream with `limit`, or the tunnel with 1008); none is a panic (contract:
/// "Binary frame format").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// Fewer than [`HEADER_BYTES`] bytes: not even a type byte and a stream id.
    TooShort { got: usize },
    /// The type byte is none of the nine types; the text bit is only legal on `data`.
    UnknownType(u8),
    /// The stream id is 0 on a frame other than ping and pong, or non-zero on ping or pong.
    StreamId { ty: FrameType, stream: u32 },
    /// `end`, `ping` and `pong` need an empty payload and `credit` exactly four bytes; the
    /// other types have no fixed length (`data` and `data-more` may be empty).
    PayloadLength { ty: FrameType, expected: usize, got: usize },
    /// An `open`, `head` or `close` payload is not UTF-8.
    InvalidUtf8 { ty: FrameType },
    /// An `open`, `head` or `close` payload is not the JSON the contract names: wrong shape,
    /// a missing field, a status outside u16, a close code outside the set. `message` is the
    /// parser's own explanation.
    InvalidJson { ty: FrameType, message: String },
    /// The payload is longer than the negotiated limit allows (contract: "Streams", limits).
    Limit { ty: FrameType, max: u32, got: usize },
}

impl DecodeError {
    /// The stable code of the refusal, as the vectors file spells it.
    pub const fn kind(&self) -> &'static str {
        match self {
            DecodeError::TooShort { .. } => "too_short",
            DecodeError::UnknownType(_) => "unknown_type",
            DecodeError::StreamId { .. } => "stream_id",
            DecodeError::PayloadLength { .. } => "payload_length",
            DecodeError::InvalidUtf8 { .. } => "invalid_utf8",
            DecodeError::InvalidJson { .. } => "invalid_json",
            DecodeError::Limit { .. } => "limit",
        }
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::TooShort { got } => write!(f, "frame of {got} byte(s) is shorter than the {HEADER_BYTES}-byte header"),
            DecodeError::UnknownType(byte) => write!(f, "unknown frame type 0x{byte:02x}"),
            DecodeError::StreamId { ty, stream } => write!(f, "{ty} frame carries stream id {stream}: ping and pong carry 0, every other type a non-zero id"),
            DecodeError::PayloadLength { ty, expected, got } => write!(f, "{ty} payload is {got} byte(s), expected {expected}"),
            DecodeError::InvalidUtf8 { ty } => write!(f, "{ty} payload is not UTF-8"),
            DecodeError::InvalidJson { ty, message } => write!(f, "{ty} payload is not the contract's JSON: {message}"),
            DecodeError::Limit { ty, max, got } => write!(f, "{ty} payload is {got} byte(s), over the limit of {max}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Encode one frame: the type byte, the big-endian stream id (0 for ping and pong), the
/// payload (contract: "Binary frame format").
///
/// Infallible: a frame always encodes. The JSON payloads are written in serde_json's compact
/// form with the contract's field order, and `decode` of the result is the same frame again.
pub fn encode(frame: &Frame) -> Bytes {
    let ty = frame.ty();
    let text = matches!(frame, Frame::Data { text: true, .. });
    let stream = frame.stream().map_or(0, StreamId::get);
    let mut out = BytesMut::with_capacity(HEADER_BYTES + 16);
    out.put_u8(ty.wire_byte() | if text { TEXT_BIT } else { 0 });
    out.put_u32(stream);
    match frame {
        Frame::Open { request, .. } => put_json(&mut out, request),
        Frame::Head { head, .. } => put_json(&mut out, head),
        Frame::Close { reason, .. } => put_json(&mut out, reason),
        Frame::Data { payload, .. } | Frame::DataMore { payload, .. } => out.extend_from_slice(payload),
        Frame::Credit { bytes, .. } => out.put_u32(*bytes),
        Frame::End { .. } | Frame::Ping | Frame::Pong => {}
    }
    out.freeze()
}

/// Append the compact JSON of a payload struct. The three payload types are plain strings,
/// numbers and vectors, whose serialization cannot fail.
fn put_json<T: Serialize>(out: &mut BytesMut, value: &T) {
    let json = serde_json::to_vec(value).expect("the payload structs serialize without error");
    out.extend_from_slice(&json);
}

/// Decode one frame and validate every byte of it (contract: "Binary frame format"). Never
/// panics; see [`DecodeError`] for the refusals and their order.
pub fn decode(bytes: &[u8]) -> Result<Frame, DecodeError> {
    let (ty, text, stream, payload) = split(bytes)?;
    decode_payload(ty, text, stream, payload)
}

/// [`decode`] under the negotiated limits: an `open` or `head` payload over
/// `max_header_bytes` or a `data` or `data-more` payload over `max_data_bytes` is refused
/// before the payload is parsed (contract: "Streams", limits).
pub fn decode_with_limits(bytes: &[u8], limits: &Limits) -> Result<Frame, DecodeError> {
    let (ty, text, stream, payload) = split(bytes)?;
    limits.check_payload(ty, payload.len())?;
    decode_payload(ty, text, stream, payload)
}

/// The header of a frame without validating its payload: the type, the text bit and the
/// stream id as written, even when the rest of the frame is refused (contract: "Binary frame
/// format"). For a receiver that must name the stream of a frame it is about to refuse.
pub fn peek(bytes: &[u8]) -> Result<(FrameType, bool, u32), DecodeError> {
    split(bytes).map(|(ty, text, stream, _)| (ty, text, stream))
}

/// The header of a well-shaped frame: type, text bit, stream id and the payload slice.
fn split(bytes: &[u8]) -> Result<(FrameType, bool, u32, &[u8]), DecodeError> {
    if bytes.len() < HEADER_BYTES {
        return Err(DecodeError::TooShort { got: bytes.len() });
    }
    let (ty, text) = FrameType::from_wire_byte(bytes[0]).ok_or(DecodeError::UnknownType(bytes[0]))?;
    let stream = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    Ok((ty, text, stream, &bytes[HEADER_BYTES..]))
}

fn decode_payload(ty: FrameType, text: bool, stream: u32, payload: &[u8]) -> Result<Frame, DecodeError> {
    // The payload length of the fixed-size types, before anything is parsed.
    let expected = match ty {
        FrameType::Open | FrameType::Head | FrameType::Close | FrameType::Data | FrameType::DataMore => None,
        FrameType::Credit => Some(4),
        FrameType::End | FrameType::Ping | FrameType::Pong => Some(0),
    };
    if let Some(expected) = expected
        && payload.len() != expected
    {
        return Err(DecodeError::PayloadLength { ty, expected, got: payload.len() });
    }
    Ok(match ty {
        FrameType::Ping if stream == 0 => Frame::Ping,
        FrameType::Pong if stream == 0 => Frame::Pong,
        FrameType::End => Frame::End { stream: stream_id(ty, stream)? },
        FrameType::Credit => Frame::Credit { stream: stream_id(ty, stream)?, bytes: u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) },
        FrameType::Data => Frame::Data { stream: stream_id(ty, stream)?, text, payload: Bytes::copy_from_slice(payload) },
        FrameType::DataMore => Frame::DataMore { stream: stream_id(ty, stream)?, payload: Bytes::copy_from_slice(payload) },
        FrameType::Open => Frame::Open { stream: stream_id(ty, stream)?, request: parse_json(ty, payload)? },
        FrameType::Head => Frame::Head { stream: stream_id(ty, stream)?, head: parse_json(ty, payload)? },
        FrameType::Close => Frame::Close { stream: stream_id(ty, stream)?, reason: parse_json(ty, payload)? },
        // Ping or pong with a non-zero stream id; the empty payload was checked above.
        FrameType::Ping | FrameType::Pong => return Err(DecodeError::StreamId { ty, stream }),
    })
}

/// The non-zero stream id of every frame but ping and pong.
fn stream_id(ty: FrameType, stream: u32) -> Result<StreamId, DecodeError> {
    StreamId::new(stream).ok_or(DecodeError::StreamId { ty, stream })
}

/// The JSON payload of `open`, `head` or `close`: UTF-8 first, then the contract's shape.
fn parse_json<T: DeserializeOwned>(ty: FrameType, payload: &[u8]) -> Result<T, DecodeError> {
    let text = from_utf8(payload).map_err(|_| DecodeError::InvalidUtf8 { ty })?;
    serde_json::from_str(text).map_err(|error| DecodeError::InvalidJson { ty, message: error.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::{CloseCode, CloseReason, OpenRequest, ResponseHead};
    use crate::vectors::hex_decode;

    fn id(n: u32) -> StreamId {
        StreamId::new(n).expect("non-zero")
    }

    fn request() -> OpenRequest {
        OpenRequest { method: "GET".into(), path: "/api/x?y=1".into(), headers: vec![("host".into(), "m1.localhost".into())] }
    }

    #[test]
    fn ping_pong_end_and_credit_wire_bytes_are_pinned() {
        assert_eq!(encode(&Frame::Ping).as_ref(), &[0x07, 0, 0, 0, 0]);
        assert_eq!(encode(&Frame::Pong).as_ref(), &[0x08, 0, 0, 0, 0]);
        // Stream id 0x000001ff: big-endian, above 255.
        assert_eq!(encode(&Frame::End { stream: id(511) }).as_ref(), &[0x04, 0x00, 0x00, 0x01, 0xff]);
        // Stream id 0x01020304 and 0x00010000 more bytes: both fields big-endian.
        assert_eq!(encode(&Frame::Credit { stream: id(0x0102_0304), bytes: 0x0001_0000 }).as_ref(), &[0x06, 0x01, 0x02, 0x03, 0x04, 0x00, 0x01, 0x00, 0x00]);
        assert_eq!(decode(&[0x07, 0, 0, 0, 0]).unwrap(), Frame::Ping);
        assert_eq!(decode(&[0x08, 0, 0, 0, 0]).unwrap(), Frame::Pong);
        assert_eq!(decode(&[0x04, 0x00, 0x00, 0x01, 0xff]).unwrap(), Frame::End { stream: id(511) });
        assert_eq!(decode(&[0x06, 0x01, 0x02, 0x03, 0x04, 0x00, 0x01, 0x00, 0x00]).unwrap(), Frame::Credit { stream: id(0x0102_0304), bytes: 0x0001_0000 });
    }

    #[test]
    fn the_text_bit_marks_a_text_data_frame_and_is_illegal_elsewhere() {
        let text = encode(&Frame::Data { stream: id(9), text: true, payload: Bytes::from_static(b"hi") });
        let binary = encode(&Frame::Data { stream: id(9), text: false, payload: Bytes::from_static(b"hi") });
        assert_eq!(text.as_ref(), &[0x83, 0, 0, 0, 9, b'h', b'i']);
        assert_eq!(binary.as_ref(), &[0x03, 0, 0, 0, 9, b'h', b'i']);
        assert_eq!(decode(&text).unwrap(), Frame::Data { stream: id(9), text: true, payload: Bytes::from_static(b"hi") });
        assert_eq!(decode(&binary).unwrap(), Frame::Data { stream: id(9), text: false, payload: Bytes::from_static(b"hi") });
        // An empty data frame is a frame.
        let empty = decode(&[0x03, 0, 0, 0, 9]).unwrap();
        assert_eq!(empty, Frame::Data { stream: id(9), text: false, payload: Bytes::new() });
        assert_eq!(encode(&empty).as_ref(), &[0x03, 0, 0, 0, 9]);
        for byte in [0x81, 0x82, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89] {
            let bytes = [byte, 0, 0, 0, 1];
            assert_eq!(decode(&bytes), Err(DecodeError::UnknownType(byte)), "0x{byte:02x}");
        }
        assert_eq!(FrameType::from_wire_byte(0x83), Some((FrameType::Data, true)));
        assert_eq!(FrameType::from_wire_byte(0x03), Some((FrameType::Data, false)));
        for byte in [0x00, 0x0a, 0x7f, 0x80, 0xff] {
            assert_eq!(FrameType::from_wire_byte(byte), None, "0x{byte:02x}");
        }
    }

    /// `data-more` (2026-12-07): type 9, no text bit, any payload length, a stream id like
    /// `data`, and it takes credit like `data`.
    #[test]
    fn a_data_more_frame_is_a_piece_with_no_text_bit() {
        let piece = encode(&Frame::DataMore { stream: id(9), payload: Bytes::from_static(b"he") });
        assert_eq!(piece.as_ref(), &[0x09, 0, 0, 0, 9, b'h', b'e']);
        assert_eq!(decode(&piece).unwrap(), Frame::DataMore { stream: id(9), payload: Bytes::from_static(b"he") });
        // An empty piece is a frame, as an empty data frame is.
        let empty = decode(&[0x09, 0, 0, 0, 9]).unwrap();
        assert_eq!(empty, Frame::DataMore { stream: id(9), payload: Bytes::new() });
        assert_eq!(encode(&empty).as_ref(), &[0x09, 0, 0, 0, 9]);
        assert_eq!(empty.ty(), FrameType::DataMore);
        assert_eq!(empty.stream(), Some(id(9)));
        // The text bit is illegal on it, and it needs a stream id.
        assert_eq!(decode(&[0x89, 0, 0, 0, 9, b'x']), Err(DecodeError::UnknownType(0x89)));
        assert_eq!(decode(&[0x09, 0, 0, 0, 0, b'x']), Err(DecodeError::StreamId { ty: FrameType::DataMore, stream: 0 }));
        // decode(encode(frame)) is the frame, in every type.
        for ty in FrameType::ALL {
            assert_eq!(FrameType::from_wire_byte(ty.wire_byte()).map(|(t, _)| t), Some(ty), "{ty}");
        }
        // The name the vectors file carries is the name serde writes, for every type.
        for ty in FrameType::ALL {
            assert_eq!(serde_json::to_string(&ty).unwrap(), format!("\"{}\"", ty.as_str()), "{ty}");
        }
    }

    #[test]
    fn json_payloads_are_compact_and_in_field_order() {
        let open = encode(&Frame::Open { stream: id(7), request: request() });
        assert_eq!(open.as_ref(), b"\x01\x00\x00\x00\x07{\"method\":\"GET\",\"path\":\"/api/x?y=1\",\"headers\":[[\"host\",\"m1.localhost\"]]}");
        let head = encode(&Frame::Head { stream: id(7), head: ResponseHead { status: 101, headers: vec![("upgrade".into(), "websocket".into())] } });
        assert_eq!(head.as_ref(), b"\x02\x00\x00\x00\x07{\"status\":101,\"headers\":[[\"upgrade\",\"websocket\"]]}");
        let close = encode(&Frame::Close { stream: id(7), reason: CloseReason::new(CloseCode::UpstreamError, "ECONNRESET \"x\" \\ y") });
        assert_eq!(close.as_ref(), b"\x05\x00\x00\x00\x07{\"code\":\"upstream_error\",\"message\":\"ECONNRESET \\\"x\\\" \\\\ y\"}");
        assert_eq!(decode(&open).unwrap(), Frame::Open { stream: id(7), request: request() });
        assert_eq!(decode(&head).unwrap().ty(), FrameType::Head);
        assert_eq!(decode(&close).unwrap(), Frame::Close { stream: id(7), reason: CloseReason::new(CloseCode::UpstreamError, "ECONNRESET \"x\" \\ y") });
        // The vectors file's first open frame, by hand.
        let hex = hex_decode("01000000077b226d6574686f64223a22474554222c2270617468223a222f6170692f783f793d31222c2268656164657273223a5b5b22686f7374222c226d312e6c6f63616c686f7374225d5d7d").unwrap();
        assert_eq!(hex, open.to_vec());
    }

    #[test]
    fn every_refusal_is_named() {
        let open = encode(&Frame::Open { stream: id(7), request: request() });
        let mut cases: Vec<(DecodeError, Vec<u8>)> = Vec::new();
        for n in 0..HEADER_BYTES {
            cases.push((DecodeError::TooShort { got: n }, open[..n].to_vec()));
        }
        cases.push((DecodeError::UnknownType(0x00), vec![0, 0, 0, 0, 0]));
        cases.push((DecodeError::UnknownType(0x0a), vec![10, 0, 0, 0, 1]));
        cases.push((DecodeError::UnknownType(0x89), vec![0x89, 0, 0, 0, 1]));
        cases.push((DecodeError::StreamId { ty: FrameType::DataMore, stream: 0 }, vec![9, 0, 0, 0, 0, b'x']));
        let mut zero = open.to_vec();
        zero[1..5].copy_from_slice(&[0; 4]);
        cases.push((DecodeError::StreamId { ty: FrameType::Open, stream: 0 }, zero.to_vec()));
        cases.push((DecodeError::StreamId { ty: FrameType::Ping, stream: 1 }, vec![7, 0, 0, 0, 1]));
        cases.push((DecodeError::StreamId { ty: FrameType::Pong, stream: u32::MAX }, vec![8, 0xff, 0xff, 0xff, 0xff]));
        cases.push((DecodeError::PayloadLength { ty: FrameType::Ping, expected: 0, got: 1 }, vec![7, 0, 0, 0, 0, 0]));
        cases.push((DecodeError::PayloadLength { ty: FrameType::End, expected: 0, got: 1 }, vec![4, 0, 0, 0, 1, 0]));
        cases.push((DecodeError::PayloadLength { ty: FrameType::Credit, expected: 4, got: 3 }, vec![6, 0, 0, 0, 1, 0, 0, 0]));
        cases.push((DecodeError::PayloadLength { ty: FrameType::Credit, expected: 4, got: 5 }, vec![6, 0, 0, 0, 1, 0, 0, 0, 0, 0]));
        let bad_utf8 = [vec![2, 0, 0, 0, 1], b"{\"status\":200,\"headers\":[[\"x\",\"".to_vec(), vec![0xff], b"\"]]}".to_vec()].concat();
        cases.push((DecodeError::InvalidUtf8 { ty: FrameType::Head }, bad_utf8));
        for (ty, payload) in [
            (FrameType::Open, &b"{"[..]),
            (FrameType::Open, &b"[]"[..]),
            (FrameType::Open, &b"{\"method\":\"GET\",\"path\":\"/\"}"[..]),
            (FrameType::Head, &b"{\"status\":70000,\"headers\":[]}"[..]),
            (FrameType::Close, &b"{\"code\":\"nope\",\"message\":\"\"}"[..]),
        ] {
            let mut bytes = vec![ty.wire_byte(), 0, 0, 0, 1];
            bytes.extend_from_slice(payload);
            let err = decode(&bytes).expect_err("a refusal");
            assert!(matches!(err, DecodeError::InvalidJson { ty: t, .. } if t == ty), "{ty}: {err}");
            assert_eq!(err.kind(), "invalid_json");
            let DecodeError::InvalidJson { message, .. } = &err else { panic!("not an InvalidJson: {err}") };
            assert!(!message.is_empty(), "the parser's message travels along");
        }
        for (want, bytes) in cases {
            assert_eq!(decode(&bytes), Err(want.clone()), "{bytes:02x?}");
        }
        assert_eq!(decode(&[]), Err(DecodeError::TooShort { got: 0 }));
        // The fixed payload length is reported before the stream id.
        assert_eq!(decode(&[7, 0, 0, 0, 1, 0]), Err(DecodeError::PayloadLength { ty: FrameType::Ping, expected: 0, got: 1 }));
    }

    #[test]
    fn peek_reads_the_header_without_judging_the_payload() {
        assert_eq!(peek(&[0x07, 0, 0, 0, 0, 0]), Ok((FrameType::Ping, false, 0)));
        assert_eq!(peek(&[0x83, 0, 0, 0, 9, b'h']), Ok((FrameType::Data, true, 9)));
        assert_eq!(peek(&[0x01, 0, 0, 0, 0]), Ok((FrameType::Open, false, 0)), "an id of 0 is read as written");
        assert_eq!(peek(&[0x01, 0, 0, 0]), Err(DecodeError::TooShort { got: 4 }));
        assert_eq!(peek(&[]), Err(DecodeError::TooShort { got: 0 }));
        assert_eq!(peek(&[0x81, 0, 0, 0, 1]), Err(DecodeError::UnknownType(0x81)));
        assert_eq!(peek(&[0x09, 0, 0, 0, 9, b'h']), Ok((FrameType::DataMore, false, 9)));
        assert_eq!(peek(&[0x89, 0, 0, 0, 9]), Err(DecodeError::UnknownType(0x89)));
    }

    #[test]
    fn refusal_messages_and_kinds_are_stable() {
        let cases = [
            (DecodeError::TooShort { got: 3 }, "too_short", "frame of 3 byte(s) is shorter than the 5-byte header"),
            (DecodeError::UnknownType(0x81), "unknown_type", "unknown frame type 0x81"),
            (DecodeError::StreamId { ty: FrameType::Open, stream: 0 }, "stream_id", "open frame carries stream id 0: ping and pong carry 0, every other type a non-zero id"),
            (DecodeError::PayloadLength { ty: FrameType::Credit, expected: 4, got: 2 }, "payload_length", "credit payload is 2 byte(s), expected 4"),
            (DecodeError::InvalidUtf8 { ty: FrameType::Head }, "invalid_utf8", "head payload is not UTF-8"),
            (DecodeError::Limit { ty: FrameType::Data, max: 8, got: 9 }, "limit", "data payload is 9 byte(s), over the limit of 8"),
        ];
        for (error, kind, message) in cases {
            assert_eq!(error.kind(), kind);
            assert_eq!(error.to_string(), message);
        }
    }

    #[test]
    fn deeply_nested_json_is_a_refusal_not_a_crash() {
        // A typed payload never descends into the nesting: the first bracket where a string
        // belongs is a type error, long before any recursion limit.
        let mut payload = b"{\"method\":\"GET\",\"path\":\"/\",\"headers\":".to_vec();
        payload.extend(std::iter::repeat_n(b'[', 100_000));
        payload.extend(std::iter::repeat_n(b']', 100_000));
        payload.push(b'}');
        let mut bytes = vec![1, 0, 0, 0, 1];
        bytes.extend_from_slice(&payload);
        let err = decode(&bytes).expect_err("a refusal");
        assert!(matches!(err, DecodeError::InvalidJson { .. }), "{err}");
        assert!(err.to_string().contains("expected a string"), "{err}");
        // The one free-JSON field of the codec (machine capabilities) takes any nesting, and
        // the parser's recursion limit turns an attack into an error rather than a crash.
        let mut deep = br#"{"t":"machine","id":"m","name":"n","capabilities":"#.to_vec();
        deep.extend(std::iter::repeat_n(b'[', 100_000));
        deep.extend(std::iter::repeat_n(b']', 100_000));
        deep.push(b'}');
        let err = serde_json::from_slice::<crate::ConnectionMessage>(&deep).expect_err("a refusal");
        assert!(err.to_string().contains("recursion limit exceeded"), "{err}");
    }

    #[test]
    fn every_stream_id_round_trips_and_zero_is_not_one() {
        assert_eq!(StreamId::new(0), None);
        for n in [1u32, 255, 256, 65535, 65536, 0x0102_0304, u32::MAX] {
            let stream = StreamId::new(n).unwrap();
            let bytes = encode(&Frame::End { stream });
            assert_eq!(bytes.as_ref(), [0x04].iter().copied().chain(n.to_be_bytes()).collect::<Vec<u8>>());
            assert_eq!(decode(&bytes), Ok(Frame::End { stream }));
            assert_eq!(u32::from(stream), n);
            assert_eq!(stream.to_string(), n.to_string());
        }
        assert_eq!(Frame::Ping.stream(), None);
        assert_eq!(Frame::Pong.ty(), FrameType::Pong);
        assert_eq!(Frame::End { stream: id(1) }.stream(), Some(id(1)));
    }

    #[test]
    fn limits_refuse_oversized_payloads_before_parsing_them() {
        let limits = Limits { max_header_bytes: 16, max_data_bytes: 8 };
        let data = encode(&Frame::Data { stream: id(1), text: false, payload: vec![0u8; 9].into() });
        assert_eq!(decode(&data).unwrap().ty(), FrameType::Data);
        assert_eq!(decode_with_limits(&data, &limits), Err(DecodeError::Limit { ty: FrameType::Data, max: 8, got: 9 }));
        // An oversized open that is also malformed JSON: the limit is reported, nothing is parsed.
        let open = [vec![1, 0, 0, 0, 1], vec![b'{'; 17]].concat();
        assert_eq!(decode_with_limits(&open, &limits), Err(DecodeError::Limit { ty: FrameType::Open, max: 16, got: 17 }));
        assert!(matches!(decode_with_limits(&open, &Limits::DEFAULT), Err(DecodeError::InvalidJson { .. })));
        // Close payloads are not limited by the header limit; a short open passes.
        let close = encode(&Frame::Close { stream: id(1), reason: CloseReason::new(CloseCode::Limit, "x".repeat(40)) });
        assert!(decode_with_limits(&close, &limits).is_ok());
        let short_open = encode(&Frame::Open { stream: id(1), request: OpenRequest { method: "GET".into(), path: "/".into(), headers: Vec::new() } });
        assert_eq!(short_open.len() - HEADER_BYTES, 40, "the compact JSON of a bodyless GET");
        assert!(decode_with_limits(&short_open, &Limits { max_header_bytes: 40, max_data_bytes: 8 }).is_ok());
        assert!(decode_with_limits(&short_open, &Limits { max_header_bytes: 39, max_data_bytes: 8 }).is_err());
    }
}
