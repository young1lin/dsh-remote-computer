//! The golden frames of `vectors/v0.json` (contract: "Vectors"), loaded by path so the tests
//! of this crate, the Hub and the gate run the same bytes.
//!
//! [`golden`] is the list the file is generated from (`cargo run -p page-tunnel --example
//! gen-vectors`, checked with `-- --check` and by this crate's own tests), [`Vectors::load_v0`]
//! reads the file back. A valid case names the frame `type` and `stream` its `hex` decodes
//! to and re-encodes to byte for byte; an invalid case names the `error` code `decode`
//! refuses it with. An optional `limits` object runs the case under those limits instead of
//! plain `decode`.

use std::path::{Path, PathBuf};

use bytes::Bytes;
use serde::{Deserialize, Serialize};

use crate::frame::{decode, decode_with_limits, encode, DecodeError, Frame, FrameType, StreamId, HEADER_BYTES};
use crate::limits::Limits;
use crate::payload::{CloseCode, CloseReason, Headers, OpenRequest, ResponseHead};
use crate::VERSION;

/// The vectors directory of this crate (absolute, from the crate's own manifest directory).
pub fn vectors_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors")
}

/// The golden frames of page-tunnel/0 (contract: "Vectors").
pub fn v0_path() -> PathBuf {
    vectors_dir().join("v0.json")
}

/// Read and parse `v0.json` by path; the error names the path (contract: "Vectors"). This is
/// how the Hub's and the gate's tests load the same frames as this crate.
pub fn load_v0() -> Result<Vectors, String> {
    Vectors::load_v0()
}

/// The vectors file: a protocol tag, a note and the cases (contract: "Vectors").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vectors {
    /// Always [`VERSION`].
    pub protocol: String,
    /// How to read and regenerate the file.
    #[serde(default)]
    pub note: String,
    /// The cases, valid and invalid, in generation order.
    pub cases: Vec<Case>,
}

/// One case of the vectors file (contract: "Vectors").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Case {
    /// What the case shows.
    pub name: String,
    /// The frame type the type byte names, when it names one.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub ty: Option<FrameType>,
    /// The stream id a valid case decodes to (0 for ping and pong).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<u32>,
    /// The whole WebSocket binary message, lower-case hex.
    pub hex: String,
    /// The [`DecodeError::kind`] an invalid case is refused with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Limits to decode under instead of plain `decode`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    /// A sentence for the reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Vectors {
    /// Read and parse `v0.json`; the error names the path.
    pub fn load_v0() -> Result<Vectors, String> {
        let path = v0_path();
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The cases whose `error` is unset.
    pub fn valid(&self) -> impl Iterator<Item = &Case> {
        self.cases.iter().filter(|c| c.error.is_none())
    }

    /// The cases whose `error` is set.
    pub fn invalid(&self) -> impl Iterator<Item = &Case> {
        self.cases.iter().filter(|c| c.error.is_some())
    }
}

impl Case {
    /// A valid case: `frame` encoded, named by its type and stream.
    pub fn valid(name: &str, frame: &Frame, note: Option<&str>) -> Case {
        Case {
            name: name.into(),
            ty: Some(frame.ty()),
            stream: Some(frame.stream().map_or(0, StreamId::get)),
            hex: hex_encode(&encode(frame)),
            error: None,
            limits: None,
            note: note.map(str::to_owned),
        }
    }

    /// An invalid case: the raw `bytes` and the refusal code expected of `decode`.
    pub fn invalid(name: &str, bytes: &[u8], error: &'static str, note: Option<&str>) -> Case {
        let ty = bytes.first().and_then(|byte| FrameType::from_wire_byte(*byte)).map(|(ty, _)| ty);
        Case { name: name.into(), ty, stream: None, hex: hex_encode(bytes), error: Some(error.into()), limits: None, note: note.map(str::to_owned) }
    }

    /// The same case under `limits` (`decode_with_limits` instead of `decode`).
    pub fn limited(mut self, limits: Limits) -> Case {
        self.limits = Some(limits);
        self
    }

    /// The case's bytes from their hex.
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        hex_decode(&self.hex)
    }

    /// Decode the case's bytes the way the case says: under its limits when it has some.
    pub fn decode(&self, bytes: &[u8]) -> Result<Frame, DecodeError> {
        match &self.limits {
            Some(limits) => decode_with_limits(bytes, limits),
            None => decode(bytes),
        }
    }

    /// Whether the codec does what the case says: a valid case decodes to the frame type and
    /// stream it names and re-encodes to the same bytes; an invalid case is refused with its
    /// error code. `Ok(Some(frame))` for a valid case, `Ok(None)` for an invalid one.
    pub fn verify(&self) -> Result<Option<Frame>, String> {
        let bytes = self.bytes()?;
        if let Some(ty) = self.ty {
            let named = bytes.first().and_then(|byte| FrameType::from_wire_byte(*byte)).map(|(ty, _)| ty);
            if named != Some(ty) {
                return Err(format!("case {:?}: the type byte does not name {ty}", self.name));
            }
        }
        match (&self.error, self.decode(&bytes)) {
            (None, Ok(frame)) => {
                let stream = frame.stream().map_or(0, StreamId::get);
                if self.stream.is_some_and(|named| named != stream) {
                    return Err(format!("case {:?}: stream id {stream} is not the one named", self.name));
                }
                if encode(&frame).as_ref() != bytes {
                    return Err(format!("case {:?}: re-encoding is not byte for byte", self.name));
                }
                Ok(Some(frame))
            }
            (Some(code), Err(error)) if code == error.kind() => Ok(None),
            (expected, got) => {
                let expected = match expected {
                    Some(code) => format!("error {code}"),
                    None => "a frame".to_owned(),
                };
                let got = match got {
                    Ok(frame) => format!("a frame: {frame:?}"),
                    Err(error) => format!("error {} ({error})", error.kind()),
                };
                Err(format!("case {:?}: expected {expected}, got {got}", self.name))
            }
        }
    }
}

/// A frame assembled by hand, for cases the typed API cannot build (an id of 0, a payload on a
/// ping): type byte, stream id, payload.
pub fn raw(type_byte: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER_BYTES + payload.len());
    bytes.push(type_byte);
    bytes.extend_from_slice(&stream.to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// Lower-case hex.
pub fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Lower-case hex, upper-case accepted; the error names the bad digit.
pub fn hex_decode(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return Err(format!("hex of odd length: {text:?}"));
    }
    fn digit(byte: u8) -> Result<u8, String> {
        match byte {
            b'0'..=b'9' => Ok(byte - b'0'),
            b'a'..=b'f' => Ok(byte - b'a' + 10),
            b'A'..=b'F' => Ok(byte - b'A' + 10),
            other => Err(format!("not a hex digit: {:?}", other as char)),
        }
    }
    text.as_bytes().as_chunks::<2>().0.iter().map(|pair| Ok(digit(pair[0])? << 4 | digit(pair[1])?)).collect()
}

/// The golden list the file is generated from (contract: "Vectors": every type, a text and a
/// binary data frame, a stream id above 255, a close with each code, and the invalid inputs
/// truncated, unknown type and bad JSON, plus every other refusal).
pub fn golden() -> Vectors {
    let id = |n: u32| StreamId::new(n).expect("non-zero");
    let pairs = |pairs: &[(&str, &str)]| pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect::<Headers>();
    let close = |code: CloseCode, message: &str| CloseReason::new(code, message);
    let kind = |error: DecodeError| error.kind();
    let bad_json = |ty: FrameType| DecodeError::InvalidJson { ty, message: String::new() }.kind();
    let over_limit = |ty: FrameType| DecodeError::Limit { ty, max: 0, got: 0 }.kind();
    let mut cases = vec![
        Case::valid("ping", &Frame::Ping, Some("type 7, stream id 0, no payload")),
        Case::valid("pong", &Frame::Pong, Some("type 8, stream id 0, no payload")),
        Case::valid(
            "open get with ordered headers",
            &Frame::Open {
                stream: id(7),
                request: OpenRequest {
                    method: "GET".into(),
                    path: "/api/sessions?x=1&y=%202".into(),
                    headers: pairs(&[("host", "office-pc.localhost"), ("accept", "text/html"), ("accept", "*/*")]),
                },
            },
            Some("a repeated header name keeps its order"),
        ),
        Case::valid(
            "open post without headers",
            &Frame::Open { stream: id(8), request: OpenRequest { method: "POST".into(), path: "/api/op".into(), headers: Vec::new() } },
            Some("headers is [] rather than absent"),
        ),
        Case::valid(
            "open websocket upgrade",
            &Frame::Open {
                stream: id(9),
                request: OpenRequest {
                    method: "GET".into(),
                    path: "/api/events".into(),
                    headers: pairs(&[("host", "office-pc.localhost"), ("connection", "Upgrade"), ("upgrade", "websocket")]),
                },
            },
            Some("the upgrade is the header pair upgrade: websocket"),
        ),
        Case::valid(
            "head 200",
            &Frame::Head { stream: id(7), head: ResponseHead { status: 200, headers: pairs(&[("content-type", "text/html; charset=utf-8"), ("content-length", "138")]) } },
            None,
        ),
        Case::valid(
            "head 101 websocket",
            &Frame::Head { stream: id(9), head: ResponseHead { status: 101, headers: pairs(&[("upgrade", "websocket"), ("connection", "Upgrade")]) } },
            Some("the answer to the upgrade open"),
        ),
        Case::valid("data binary", &Frame::Data { stream: id(9), text: false, payload: Bytes::from_static(&[0xde, 0xad, 0xbe, 0xef, 0x00]) }, Some("type byte 0x03")),
        Case::valid("data text", &Frame::Data { stream: id(9), text: true, payload: Bytes::from_static(b"hello\n") }, Some("type byte 0x83: the text bit marks a text WebSocket message")),
        Case::valid("data empty", &Frame::Data { stream: id(9), text: false, payload: Bytes::new() }, None),
        Case::valid("data-more", &Frame::DataMore { stream: id(9), payload: Bytes::from_static(b"hel") }, Some("type byte 0x09: a piece of a WebSocket message, the kind given by the final data frame")),
        Case::valid("data-more empty", &Frame::DataMore { stream: id(9), payload: Bytes::new() }, None),
        Case::valid("end", &Frame::End { stream: id(511) }, Some("stream id 0x000001ff: big-endian, above 255")),
        Case::valid("credit", &Frame::Credit { stream: id(0x0102_0304), bytes: 0x0001_0000 }, Some("stream id 01 02 03 04 and 65 536 more bytes: both fields big-endian")),
        Case::valid("close revoked", &Frame::Close { stream: id(42), reason: close(CloseCode::Revoked, "device revoked") }, None),
        Case::valid("close aborted", &Frame::Close { stream: id(42), reason: close(CloseCode::Aborted, "browser went away") }, None),
        Case::valid("close limit", &Frame::Close { stream: id(42), reason: close(CloseCode::Limit, "data frame of 1048577 bytes over maxDataBytes 1048576") }, None),
        Case::valid(
            "close upstream_error",
            &Frame::Close { stream: id(42), reason: close(CloseCode::UpstreamError, "upstream closed the socket mid-body (\"ECONNRESET\")") },
            Some("the message is JSON-escaped like any string"),
        ),
    ];
    let small = Limits::new(16, 8);
    cases.extend([
        Case::invalid("empty input", &[], kind(DecodeError::TooShort { got: 0 }), None),
        Case::invalid("type byte only", &[0x07], kind(DecodeError::TooShort { got: 1 }), None),
        Case::invalid("header one byte short", &[0x07, 0, 0, 0], kind(DecodeError::TooShort { got: 4 }), None),
        Case::invalid("type 0", &raw(0x00, 0, b""), kind(DecodeError::UnknownType(0)), None),
        Case::invalid("type 10", &raw(0x0a, 0, b""), kind(DecodeError::UnknownType(10)), None),
        Case::invalid("text bit on a data-more", &raw(0x89, 1, b"x"), kind(DecodeError::UnknownType(0x89)), Some("0x80 is only legal on data")),
        Case::invalid("data-more with stream id 0", &raw(0x09, 0, b"x"), kind(DecodeError::StreamId { ty: FrameType::DataMore, stream: 0 }), None),
        Case::invalid("type 0xff", &raw(0xff, 0, b""), kind(DecodeError::UnknownType(0xff)), None),
        Case::invalid("text bit on an open", &raw(0x81, 1, b"{}"), kind(DecodeError::UnknownType(0x81)), Some("0x80 is only legal on data")),
        Case::invalid("open with stream id 0", &raw(0x01, 0, br#"{"method":"GET","path":"/","headers":[]}"#), kind(DecodeError::StreamId { ty: FrameType::Open, stream: 0 }), None),
        Case::invalid("ping with a stream id", &raw(0x07, 1, b""), kind(DecodeError::StreamId { ty: FrameType::Ping, stream: 1 }), None),
        Case::invalid("pong with a stream id", &raw(0x08, u32::MAX, b""), kind(DecodeError::StreamId { ty: FrameType::Pong, stream: u32::MAX }), None),
        Case::invalid("ping with a payload", &raw(0x07, 0, &[0]), kind(DecodeError::PayloadLength { ty: FrameType::Ping, expected: 0, got: 1 }), None),
        Case::invalid("end with a payload", &raw(0x04, 1, b"x"), kind(DecodeError::PayloadLength { ty: FrameType::End, expected: 0, got: 1 }), None),
        Case::invalid("credit with three bytes", &raw(0x06, 1, &[0, 0, 0]), kind(DecodeError::PayloadLength { ty: FrameType::Credit, expected: 4, got: 3 }), None),
        Case::invalid("credit with five bytes", &raw(0x06, 1, &[0, 0, 0, 0, 0]), kind(DecodeError::PayloadLength { ty: FrameType::Credit, expected: 4, got: 5 }), None),
        Case::invalid("head with a non-UTF-8 header value", &raw(0x02, 1, b"{\"status\":200,\"headers\":[[\"x\",\"\xff\"]]}"), kind(DecodeError::InvalidUtf8 { ty: FrameType::Head }), None),
        Case::invalid("open with truncated JSON", &raw(0x01, 1, b"{"), bad_json(FrameType::Open), None),
        Case::invalid("open that is an array", &raw(0x01, 1, b"[]"), bad_json(FrameType::Open), None),
        Case::invalid("head with a status outside u16", &raw(0x02, 1, b"{\"status\":70000,\"headers\":[]}") , bad_json(FrameType::Head), None),
        Case::invalid("open without headers", &raw(0x01, 1, br#"{"method":"GET","path":"/"}"#), bad_json(FrameType::Open), Some("every field the contract names is required")),
        Case::invalid("open with object headers", &raw(0x01, 1, br#"{"method":"GET","path":"/","headers":[{"name":"a","value":"b"}]}"#), bad_json(FrameType::Open), Some("headers are pairs, not objects")),
        Case::invalid("close with an unknown code", &raw(0x05, 1, br#"{"code":"nope","message":""}"#), bad_json(FrameType::Close), None),
        Case::invalid("close without a message", &raw(0x05, 1, br#"{"code":"revoked"}"#), bad_json(FrameType::Close), None),
    ]);
    let over_data = encode(&Frame::Data { stream: id(1), text: false, payload: vec![0u8; 9].into() });
    let over_piece = encode(&Frame::DataMore { stream: id(1), payload: vec![0u8; 9].into() });
    let over_open = raw(0x01, 1, &[b'{'; 17]);
    cases.extend([
        Case::invalid("data over maxDataBytes", &over_data, over_limit(FrameType::Data), Some("under limits maxHeaderBytes 16, maxDataBytes 8")).limited(small),
        Case::invalid("data-more over maxDataBytes", &over_piece, over_limit(FrameType::DataMore), Some("a piece is bounded like a data frame")).limited(small),
        Case::invalid("open over maxHeaderBytes", &over_open, over_limit(FrameType::Open), Some("refused before the JSON is parsed")).limited(small),
    ]);
    Vectors { protocol: VERSION.to_owned(), note: FILE_NOTE.to_owned(), cases }
}

/// The note at the top of the vectors file.
pub const FILE_NOTE: &str = "Golden frames of protocol/page-tunnel-v0.md. hex is one whole WebSocket binary message. A case with error unset decodes to the frame of its type and stream and re-encodes byte for byte; a case with error fails decode with that code. limits runs the case under decode_with_limits. Generated by cargo run -p page-tunnel --example gen-vectors (checked with -- --check).";

/// The file's text: pretty JSON and a trailing newline.
pub fn render(vectors: &Vectors) -> String {
    let mut text = serde_json::to_string_pretty(vectors).expect("the vectors serialize without error");
    text.push('\n');
    text
}

/// Whether the file at `path` is exactly what [`render`] writes for [`golden`] (line endings
/// aside); the error says how to regenerate.
pub fn check(path: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let want = render(&golden());
    if text.replace("\r\n", "\n") == want {
        Ok(())
    } else {
        Err(format!("{}: differs from the generator; run cargo run -p page-tunnel --example gen-vectors", path.display()))
    }
}
