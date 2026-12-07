//! The browser-facing WebSocket: RFC 6455 with the `permessage-deflate` subset of RFC 7692
//! (the record `docs/implement/hub-ws-deflate-2026-12-07.md`).
//!
//! The relayed page's WebSocket is the metered hop: the browser talks to the Hub, the Hub
//! joins the gate's `data-more` pieces into whole messages, and this codec compresses them on
//! the way out. The Hub keeps its own codec here because no maintained crate fits: tungstenite
//! (and axum's ws extract on top of it) rejects every RSV bit, fastwebsockets has no deflate,
//! and ws-tool hardcodes zlib level 9 with no threshold. flate2 (pure Rust) does the
//! compression; the framing below is the server half of RFC 6455, bounded by the same caps
//! the relay already keeps. The `/tunnel` endpoint and the gate's DSH dial are untouched.
//!
//! Every byte a browser sends is untrusted input: masking, reserved bits, fragmentation,
//! control payloads, close codes and the inflated size are all validated before anything
//! reaches the bridge, and a fault is a close frame with its code, never a panic.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::{Buf, BytesMut};
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The caps and compression settings of one browser WebSocket. The caps count ORIGINAL
/// bytes: an inbound message is bounded after inflation, an outbound one before compression.
#[derive(Clone, Copy, Debug)]
pub struct WsConfig {
    /// The most one inbound message may take, inflated (the relay's `maxDataBytes`).
    pub max_message: usize,
    /// The most one inbound frame payload may take.
    pub max_frame: usize,
    /// Outbound messages fragment at this size, after compression.
    pub fragment: usize,
    /// Text messages of at least this many bytes compress; smaller ones and binary travel as
    /// they are (RSV1 clear, which RFC 7692 allows per message).
    pub threshold: usize,
    /// The zlib level of the outbound compressor (the owner's choice: 1, as DSH itself uses).
    pub level: u32,
}

/// The agreed `permessage-deflate` parameters. Both directions reset their LZ77 context after
/// every message (`server_no_context_takeover; client_no_context_takeover`): memory is bounded
/// per message and one lost message cannot poison the next.
///
/// The Hub's compressor always uses the 15-bit window (the pure-Rust miniz_oxide backend has
/// one window size), so an offer demanding a smaller SERVER window is declined; the browser's
/// own window is negotiated down when it asks, and the Hub's 15-bit inflater reads any smaller
/// window's stream.
#[derive(Clone, Copy, Debug)]
pub struct Deflate {
    /// The window the browser's compressor may use (`client_max_window_bits`), when the offer
    /// named that parameter. `None` when the offer lacked it: RFC 7692 section 7.1.2.2 then
    /// forbids the response from carrying it. The Hub's 15-bit inflater reads any window up to
    /// 15 either way.
    pub client_window: Option<u8>,
}

/// One whole message or control event from the browser.
#[derive(Debug)]
pub enum WsEvent {
    Text(String),
    Binary(Vec<u8>),
    /// The browser's close payload: its code and reason, when it sent a valid one.
    Close(Option<(u16, String)>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
}

/// A read failure: the transport's, or a protocol fault to answer with a close code.
#[derive(Debug)]
pub enum WsError {
    Io(io::Error),
    Protocol(u16, &'static str),
}

/// The `Sec-WebSocket-Accept` of a `Sec-WebSocket-Key` (RFC 6455 section 1.3).
pub fn accept_key(key: &str) -> String {
    use base64::Engine as _;
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(key.as_bytes());
    hasher.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64::engine::general_purpose::STANDARD.encode(hasher.finalize())
}

/// The first compatible `permessage-deflate` offer, or none (the socket stays plain RFC 6455).
/// The browser's window bits 8-15 are honoured; a smaller server window, an unknown parameter,
/// or a parameter name repeated within one offer (RFC 7692 section 7.1.2) declines that offer.
/// The response always imposes no context takeover in both directions and the Hub's fixed
/// 15-bit server window (section 7.1.2.1 allows it even unoffered); `client_max_window_bits`
/// appears in the response only when the offer named it (section 7.1.2.2).
pub fn negotiate(offer: Option<&str>) -> Option<Deflate> {
    for ext in offer?.split(',') {
        let mut parts = ext.split(';').map(str::trim);
        let Some(name) = parts.next() else { continue };
        if !name.eq_ignore_ascii_case("permessage-deflate") { continue; }
        let mut deflate = Deflate { client_window: None };
        let mut compatible = true;
        let mut seen: Vec<String> = Vec::new();
        for param in parts {
            let (raw_key, value) = match param.split_once('=') {
                Some((key, value)) => (key.trim(), Some(value.trim())),
                None => (param, None),
            };
            let key = raw_key.to_ascii_lowercase();
            if seen.iter().any(|k| k == &key) {
                compatible = false;
                break;
            }
            seen.push(key.clone());
            let window = |value: Option<&str>| value.and_then(|v| v.parse::<u8>().ok()).filter(|n| (8..=15).contains(n));
            match key.as_str() {
                "server_no_context_takeover" | "client_no_context_takeover" if value.is_none() => {}
                // The Hub's compressor has one window size; only 15 is an offer it can keep.
                "server_max_window_bits" => match window(value) {
                    Some(15) => {}
                    _ => { compatible = false; break; }
                },
                "client_max_window_bits" => match value {
                    // A bare parameter means the client accepts one in the response; 15 is the
                    // Hub's inflater window.
                    None => deflate.client_window = Some(15),
                    Some(_) => match window(value) {
                        Some(bits) => deflate.client_window = Some(bits),
                        None => { compatible = false; break; }
                    },
                },
                _ => { compatible = false; break; }
            }
        }
        if compatible { return Some(deflate); }
    }
    None
}

/// The `sec-websocket-extensions` value agreeing to these parameters. `client_max_window_bits`
/// is carried only when the offer named it (RFC 7692 section 7.1.2.2); `server_max_window_bits`
/// may be carried even unoffered (section 7.1.2.1).
pub fn extension_response(deflate: &Deflate) -> String {
    let mut response = String::from("permessage-deflate; server_no_context_takeover; client_no_context_takeover; server_max_window_bits=15");
    if let Some(bits) = deflate.client_window {
        response.push_str(&format!("; client_max_window_bits={bits}"));
    }
    response
}

/// Raw deflate of one whole message (RFC 7692): the trailing `00 00 FF FF` sync marker is
/// removed, and a fresh compressor keeps the no-context-takeover promise.
fn deflate_bytes(payload: &[u8], level: u32) -> io::Result<Vec<u8>> {
    let mut compressor = Compress::new(Compression::new(level), false);
    let mut out: Vec<u8> = Vec::new();
    // compress_vec writes into the spare capacity and may stop mid-flush when it runs out;
    // loop until the whole input is consumed AND the sync marker closed the stream, so an
    // incompressible payload (which grows) still travels as one complete message.
    loop {
        out.reserve((payload.len() - compressor.total_in() as usize).max(64) + 64);
        let before_in = compressor.total_in();
        let before_out = compressor.total_out();
        compressor.compress_vec(&payload[compressor.total_in() as usize..], &mut out, FlushCompress::Sync)
            .map_err(io::Error::other)?;
        if compressor.total_in() as usize >= payload.len() && out.ends_with(&[0, 0, 0xff, 0xff]) {
            break;
        }
        if compressor.total_in() == before_in && compressor.total_out() == before_out {
            return Err(io::Error::other("deflate made no progress"));
        }
    }
    out.truncate(out.len() - 4);
    Ok(out)
}

/// Raw inflate of one whole compressed message: the sync marker is appended back, and the
/// output is bounded WHILE it grows (a small compressed frame must not inflate without limit).
fn inflate(input: &[u8], cap: usize) -> Result<Vec<u8>, WsError> {
    let mut data = Vec::with_capacity(input.len() + 4);
    data.extend_from_slice(input);
    data.extend_from_slice(&[0, 0, 0xff, 0xff]);
    let mut decompressor = Decompress::new(false);
    let mut out: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut pos = 0usize;
    loop {
        let before_in = decompressor.total_in();
        let before_out = decompressor.total_out();
        let status = decompressor.decompress(&data[pos..], &mut chunk, FlushDecompress::Sync)
            .map_err(|_| WsError::Protocol(1002, "invalid compressed message"))?;
        let produced = (decompressor.total_out() - before_out) as usize;
        if out.len() + produced > cap {
            return Err(WsError::Protocol(1009, "inflated message over the cap"));
        }
        out.extend_from_slice(&chunk[..produced]);
        pos += (decompressor.total_in() - before_in) as usize;
        if matches!(status, Status::StreamEnd) || pos >= data.len() {
            break;
        }
        if produced == 0 && decompressor.total_in() == before_in {
            return Err(WsError::Protocol(1002, "invalid compressed message"));
        }
    }
    Ok(out)
}

/// One frame off the wire, unmasked.
struct RawFrame {
    fin: bool,
    rsv1: bool,
    opcode: u8,
    payload: Vec<u8>,
}

/// The message a continuation is building.
struct Fragment {
    opcode: u8,
    compressed: bool,
    data: Vec<u8>,
}

/// The reading half: whole messages and control events, validated and inflated.
pub struct WsReader<R> {
    io: R,
    cfg: WsConfig,
    deflate: Option<Deflate>,
    buf: BytesMut,
    fragment: Option<Fragment>,
    closed: bool,
    /// Cumulative wire bytes read (the browser-hop inbound traffic counter).
    wire_in: Arc<AtomicU64>,
}

impl<R: AsyncRead + Unpin> WsReader<R> {
    pub fn new(io: R, cfg: WsConfig, deflate: Option<Deflate>, wire_in: Arc<AtomicU64>) -> Self {
        WsReader { io, cfg, deflate, buf: BytesMut::with_capacity(8 * 1024), fragment: None, closed: false, wire_in }
    }

    /// The next whole event; `None` once the browser closed or the transport ended.
    pub async fn next(&mut self) -> Result<Option<WsEvent>, WsError> {
        if self.closed {
            return Ok(None);
        }
        loop {
            // Consume every complete frame already buffered before touching the network. A message
            // split into fragments can arrive in a single read; after a non-final fragment the
            // continuation may already be here, and waiting for new bytes would stall the first
            // `next()` even though the whole message is buffered.
            match self.parse_frame()? {
                Some(frame) => {
                    if let Some(event) = self.on_frame(frame)? {
                        return Ok(Some(event));
                    }
                    // A non-final fragment accumulated; loop to parse the next buffered frame.
                }
                None => {
                    let read = self.io.read_buf(&mut self.buf).await.map_err(WsError::Io)?;
                    if read == 0 {
                        return Ok(None);
                    }
                    self.wire_in.fetch_add(read as u64, Ordering::Relaxed);
                }
            }
        }
    }

    /// One complete frame off the buffer, or `None` while its bytes are still arriving. Every
    /// rule of RFC 6455 section 5 is checked here, on the original bytes.
    fn parse_frame(&mut self) -> Result<Option<RawFrame>, WsError> {
        let buf = &self.buf;
        if buf.len() < 2 {
            return Ok(None);
        }
        let b0 = buf[0];
        let b1 = buf[1];
        let fin = b0 & 0x80 != 0;
        let rsv1 = b0 & 0x40 != 0;
        if b0 & 0x30 != 0 {
            return Err(WsError::Protocol(1002, "reserved bits set"));
        }
        let opcode = b0 & 0x0f;
        let masked = b1 & 0x80 != 0;
        let len7 = (b1 & 0x7f) as usize;
        let (len, header_len) = match len7 {
            126 => {
                if buf.len() < 4 { return Ok(None); }
                (u16::from_be_bytes([buf[2], buf[3]]) as usize, 4)
            }
            127 => {
                if buf.len() < 10 { return Ok(None); }
                let len = u64::from_be_bytes(buf[2..10].try_into().expect("eight bytes"));
                if len & (1u64 << 63) != 0 {
                    return Err(WsError::Protocol(1002, "frame length high bit set"));
                }
                if len > usize::MAX as u64 {
                    return Err(WsError::Protocol(1009, "frame over the cap"));
                }
                (len as usize, 10)
            }
            len => (len, 2),
        };
        let control = opcode >= 8;
        if control && (!fin || len > 125) {
            return Err(WsError::Protocol(1002, "invalid control frame"));
        }
        if !control && opcode > 2 {
            return Err(WsError::Protocol(1002, "unknown opcode"));
        }
        if !control && len > self.cfg.max_frame {
            return Err(WsError::Protocol(1009, "frame over the cap"));
        }
        if !masked {
            return Err(WsError::Protocol(1002, "client frame not masked"));
        }
        if rsv1 && (self.deflate.is_none() || control || opcode == 0) {
            return Err(WsError::Protocol(1002, "unexpected RSV1"));
        }
        let total = header_len + 4 + len;
        if buf.len() < total {
            return Ok(None);
        }
        let mask = [buf[header_len], buf[header_len + 1], buf[header_len + 2], buf[header_len + 3]];
        let mut payload = buf[header_len + 4..total].to_vec();
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
        self.buf.advance(total);
        Ok(Some(RawFrame { fin, rsv1, opcode, payload }))
    }

    fn on_frame(&mut self, frame: RawFrame) -> Result<Option<WsEvent>, WsError> {
        match frame.opcode {
            0x8 => {
                self.closed = true;
                Ok(Some(WsEvent::Close(parse_close(&frame.payload)?)))
            }
            0x9 => Ok(Some(WsEvent::Ping(frame.payload))),
            0xA => Ok(Some(WsEvent::Pong(frame.payload))),
            0x0 => {
                let Some(fragment) = &mut self.fragment else {
                    return Err(WsError::Protocol(1002, "continuation without a message"));
                };
                if fragment.data.len() + frame.payload.len() > self.cfg.max_message {
                    return Err(WsError::Protocol(1009, "message over the cap"));
                }
                fragment.data.extend_from_slice(&frame.payload);
                if frame.fin {
                    let fragment = self.fragment.take().expect("checked above");
                    Ok(Some(self.complete(fragment)?))
                } else {
                    Ok(None)
                }
            }
            0x1 | 0x2 => {
                if self.fragment.is_some() {
                    return Err(WsError::Protocol(1002, "new message during fragmentation"));
                }
                if frame.payload.len() > self.cfg.max_message {
                    return Err(WsError::Protocol(1009, "message over the cap"));
                }
                if frame.fin {
                    Ok(Some(self.complete(Fragment { opcode: frame.opcode, compressed: frame.rsv1, data: frame.payload })?))
                } else {
                    self.fragment = Some(Fragment { opcode: frame.opcode, compressed: frame.rsv1, data: frame.payload });
                    Ok(None)
                }
            }
            _ => Err(WsError::Protocol(1002, "unknown opcode")),
        }
    }

    fn complete(&self, fragment: Fragment) -> Result<WsEvent, WsError> {
        let data = if fragment.compressed {
            inflate(&fragment.data, self.cfg.max_message)?
        } else {
            fragment.data
        };
        if fragment.opcode == 0x1 {
            match String::from_utf8(data) {
                Ok(text) => Ok(WsEvent::Text(text)),
                Err(_) => Err(WsError::Protocol(1007, "text is not UTF-8")),
            }
        } else {
            Ok(WsEvent::Binary(data))
        }
    }
}

/// A close payload (RFC 6455 section 5.5.1): empty, or a valid code and a UTF-8 reason.
fn parse_close(payload: &[u8]) -> Result<Option<(u16, String)>, WsError> {
    if payload.is_empty() {
        return Ok(None);
    }
    if payload.len() < 2 {
        return Err(WsError::Protocol(1002, "short close payload"));
    }
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    let valid = matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999);
    if !valid {
        return Err(WsError::Protocol(1002, "invalid close code"));
    }
    match String::from_utf8(payload[2..].to_vec()) {
        Ok(reason) => Ok(Some((code, reason))),
        Err(_) => Err(WsError::Protocol(1007, "close reason is not UTF-8")),
    }
}

/// The writing half: whole messages, compressed when agreed and worth it, fragmented under
/// the frame cap. Server frames are never masked.
pub struct WsWriter<W> {
    io: W,
    cfg: WsConfig,
    deflate: Option<Deflate>,
    /// Cumulative wire bytes written (the browser-hop outbound traffic counter).
    wire_out: Arc<AtomicU64>,
}

impl<W: AsyncWrite + Unpin> WsWriter<W> {
    pub fn new(io: W, cfg: WsConfig, deflate: Option<Deflate>, wire_out: Arc<AtomicU64>) -> Self {
        WsWriter { io, cfg, deflate, wire_out }
    }

    pub async fn send_text(&mut self, text: &str) -> io::Result<()> {
        self.message(0x1, text.as_bytes()).await
    }

    pub async fn send_binary(&mut self, data: &[u8]) -> io::Result<()> {
        self.message(0x2, data).await
    }

    async fn message(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let compressed = match self.deflate {
            Some(_) if opcode == 0x1 && payload.len() >= self.cfg.threshold => {
                Some(deflate_bytes(payload, self.cfg.level)?)
            }
            _ => None,
        };
        let data: &[u8] = compressed.as_deref().unwrap_or(payload);
        let rsv1 = compressed.is_some();
        if data.is_empty() {
            return self.frame(true, rsv1, opcode, &[]).await;
        }
        let chunks: Vec<&[u8]> = data.chunks(self.cfg.fragment).collect();
        for (index, chunk) in chunks.iter().enumerate() {
            let fin = index + 1 == chunks.len();
            let first = index == 0;
            self.frame(fin, rsv1 && first, if first { opcode } else { 0x0 }, chunk).await?;
        }
        Ok(())
    }

    /// A close frame; the reason is trimmed to the 123 bytes a control payload leaves.
    pub async fn send_close(&mut self, code: u16, reason: &str) -> io::Result<()> {
        let mut end = reason.len().min(123);
        while end > 0 && !reason.is_char_boundary(end) {
            end -= 1;
        }
        let mut payload = Vec::with_capacity(2 + end);
        payload.extend_from_slice(&code.to_be_bytes());
        payload.extend_from_slice(&reason.as_bytes()[..end]);
        self.frame(true, false, 0x8, &payload).await
    }

    /// A close with no payload: the peer reads it as a normal closure (1000).
    pub async fn send_close_empty(&mut self) -> io::Result<()> {
        self.frame(true, false, 0x8, &[]).await
    }

    pub async fn send_pong(&mut self, payload: &[u8]) -> io::Result<()> {
        self.frame(true, false, 0xA, payload).await
    }

    async fn frame(&mut self, fin: bool, rsv1: bool, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mut header = Vec::with_capacity(10);
        header.push((if fin { 0x80 } else { 0 }) | (if rsv1 { 0x40 } else { 0 }) | opcode);
        let len = payload.len();
        if len < 126 {
            header.push(len as u8);
        } else if len <= 0xffff {
            header.push(126);
            header.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            header.push(127);
            header.extend_from_slice(&(len as u64).to_be_bytes());
        }
        self.io.write_all(&header).await?;
        self.io.write_all(payload).await?;
        self.wire_out.fetch_add((header.len() + payload.len()) as u64, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The RFC 6455 section 1.3 example.
    #[test]
    fn the_accept_key_is_the_rfc_vector() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn negotiation_reads_the_browser_offer() {
        let plain = negotiate(Some("permessage-deflate; client_max_window_bits")).expect("the browser offer");
        assert_eq!(plain.client_window, Some(15));
        let small = negotiate(Some("permessage-deflate; client_max_window_bits=12")).expect("a smaller client window");
        assert_eq!(small.client_window, Some(12));
        assert!(negotiate(Some("permessage-deflate; server_max_window_bits=15; client_max_window_bits=8")).is_some());
        assert!(negotiate(Some("permessage-deflate; server_no_context_takeover; client_no_context_takeover")).is_some());
        assert!(negotiate(Some("x-webkit-deflate-frame")).is_none());
        assert!(negotiate(Some("permessage-deflate; unknown_param=1")).is_none());
        assert!(negotiate(Some("permessage-deflate; server_max_window_bits=10")).is_none(), "the Hub's compressor has one window size");
        assert!(negotiate(Some("permessage-deflate; server_max_window_bits=7")).is_none());
        assert!(negotiate(Some("permessage-deflate; server_max_window_bits")).is_none(), "a bare server window is not a client offer");
        assert!(negotiate(Some("permessage-deflate; client_max_window_bits=7")).is_none());
        assert!(negotiate(None).is_none());
        let second = negotiate(Some("x-webkit-deflate-frame, permessage-deflate; client_max_window_bits")).expect("the second offer");
        assert_eq!(second.client_window, Some(15));
        let response = extension_response(&plain);
        assert!(response.contains("server_no_context_takeover") && response.contains("client_no_context_takeover"));
        assert!(response.contains("server_max_window_bits=15"));
        assert!(response.contains("client_max_window_bits=15"));
    }

    /// RFC 7692 section 7.1.2.2: an offer without `client_max_window_bits` (the simplest offer,
    /// section 7.1.3) must be answered without it. A browser always sends the parameter, so
    /// only a bare-offer client exercises this rule.
    #[test]
    fn a_bare_offer_is_answered_without_client_max_window_bits() {
        let bare = negotiate(Some("permessage-deflate")).expect("the simplest offer is accepted");
        assert_eq!(bare.client_window, None);
        let response = extension_response(&bare);
        assert!(!response.contains("client_max_window_bits"), "{response}");
        assert!(response.contains("server_max_window_bits=15"), "the server window may be carried unoffered");
        assert!(response.starts_with("permessage-deflate"));
    }

    /// RFC 7692 section 7.1.2: an offer repeating one parameter name is declined.
    #[test]
    fn an_offer_repeating_a_parameter_is_declined() {
        assert!(negotiate(Some("permessage-deflate; client_max_window_bits; client_max_window_bits")).is_none());
        assert!(negotiate(Some("permessage-deflate; client_max_window_bits=12; client_max_window_bits=15")).is_none());
        assert!(negotiate(Some("permessage-deflate; server_no_context_takeover; server_no_context_takeover")).is_none());
        assert!(negotiate(Some("permessage-deflate; server_max_window_bits=15; server_max_window_bits=15")).is_none());
        // A repeated name in a LATER offer still declines that offer; an earlier clean one wins.
        assert!(negotiate(Some("permessage-deflate, permessage-deflate; client_max_window_bits; client_max_window_bits")).is_some());
    }

    /// A compressed fixture an independent implementation produced (Node zlib, level 1,
    /// raw deflate with the sync marker removed): the codec must inflate it byte for byte.
    const NODE_FIXTURE_TEXT: &str = include_str!("ws-node-fixture.txt");
    const NODE_FIXTURE_DEFLATED: &[u8] = include_bytes!("ws-node-fixture.bin");

    #[test]
    fn inflate_reads_an_independent_compressor() {
        let out = inflate(NODE_FIXTURE_DEFLATED, 1 << 20).expect("the fixture inflates");
        assert_eq!(String::from_utf8(out).expect("utf8"), NODE_FIXTURE_TEXT);
    }

    #[test]
    fn deflate_round_trips_and_an_independent_inflater_reads_it() {
        let text = NODE_FIXTURE_TEXT;
        let compressed = deflate_bytes(text.as_bytes(), 1).expect("compresses");
        assert!(!compressed.ends_with(&[0, 0, 0xff, 0xff]), "the sync marker is removed");
        let out = inflate(&compressed, 1 << 20).expect("inflates");
        assert_eq!(String::from_utf8(out).expect("utf8"), text);
        // The fixture Node produced and our own compressor agree on the plaintext; the
        // cross-check that Node inflates OUR bytes runs in the verification script.
    }

    /// An incompressible payload: the compressed form GROWS past the input, and the flush
    /// still completes (the loop reserves capacity until the sync marker is there).
    #[test]
    fn deflate_completes_on_incompressible_bytes() {
        let mut state = 0x1234_5678u32;
        let noise: Vec<u8> = (0..100_000).map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as u8
        }).collect();
        let compressed = deflate_bytes(&noise, 1).expect("compresses");
        assert!(compressed.len() > noise.len() / 2, "noise does not shrink much");
        let out = inflate(&compressed, 1 << 20).expect("inflates");
        assert_eq!(out, noise);
    }

    #[test]
    fn inflate_is_bounded_while_it_grows() {
        // A highly compressible payload larger than the cap: the inflater must refuse it
        // without holding the whole expansion.
        let big = "a".repeat(3 << 20);
        let compressed = deflate_bytes(big.as_bytes(), 1).expect("compresses");
        assert!(compressed.len() < 100_000, "a small frame");
        match inflate(&compressed, 1 << 20) {
            Err(WsError::Protocol(1009, _)) => {}
            other => panic!("expected the cap fault, got {other:?}"),
        }
    }

    #[test]
    fn close_payloads_validate() {
        assert_eq!(parse_close(&[]).expect("empty"), None);
        assert_eq!(parse_close(&[0x03, 0xe8]).expect("1000"), Some((1000, String::new())));
        assert_eq!(parse_close(&[0x03, 0xe8, b'h', b'i']).expect("reason"), Some((1000, "hi".to_owned())));
        assert!(matches!(parse_close(&[0x03]), Err(WsError::Protocol(1002, _))));
        assert!(matches!(parse_close(&[0x03, 0xed]), Err(WsError::Protocol(1002, _))), "1005 never travels");
        assert!(matches!(parse_close(&[0x03, 0xe8, 0xff]), Err(WsError::Protocol(1007, _))));
        // 1012-1014 are registered close codes (RFC 6455 IANA); 1015 is reserved.
        for code in [1012u16, 1013, 1014] {
            assert_eq!(parse_close(&code.to_be_bytes()).expect("registered"), Some((code, String::new())));
        }
        assert!(matches!(parse_close(&1015u16.to_be_bytes()), Err(WsError::Protocol(1002, _))), "1015 reserved");
    }

    /// Throughput of the synchronous compressor on a history-page-sized payload (the review's
    /// spawn_blocking note): run with `--ignored --nocapture`. Not a pass/fail test.
    #[test]
    #[ignore]
    fn bench_deflate_throughput() {
        let unit = NODE_FIXTURE_TEXT.as_bytes();
        for mib in [1usize, 10] {
            let target = mib << 20;
            let mut payload = Vec::with_capacity(target + unit.len());
            while payload.len() < target {
                payload.extend_from_slice(unit);
            }
            payload.truncate(target);
            let start = std::time::Instant::now();
            let out = deflate_bytes(&payload, 1).expect("compresses");
            let elapsed = start.elapsed();
            eprintln!(
                "deflate level 1: {} MiB in {:?} ({:.0} MB/s), {} -> {} bytes",
                mib, elapsed, mib as f64 / elapsed.as_secs_f64(), payload.len(), out.len()
            );
        }
    }

    /// A masked client frame (RFC 6455 section 5.3): the browser always masks its payload.
    fn client_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.push((if fin { 0x80 } else { 0 }) | opcode);
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | len as u8);
        } else if len <= 0xffff {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        frame.extend_from_slice(&mask);
        for (index, byte) in payload.iter().enumerate() {
            frame.push(byte ^ mask[index % 4]);
        }
        frame
    }

    fn test_cfg() -> WsConfig {
        WsConfig { max_message: 1 << 20, max_frame: 1 << 20, fragment: 16 * 1024, threshold: 1024, level: 1 }
    }

    /// Regression: a text message split into two normal fragments that arrive in ONE write must
    /// complete on the FIRST `next()`. After the non-final frame the continuation is already
    /// buffered; the reader must consume it without waiting for new network bytes. The client
    /// stays quiet, so the old loop (which read the network after every non-final fragment)
    /// stalled here and timed out.
    #[tokio::test]
    async fn a_buffered_continuation_completes_on_the_first_next() {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let mut reader = WsReader::new(server, test_cfg(), None, Arc::new(AtomicU64::new(0)));
        let mut bytes = client_frame(false, 0x1, b"hel");
        bytes.extend(client_frame(true, 0x0, b"lo"));
        client.write_all(&bytes).await.expect("one write of both fragments");
        let event = tokio::time::timeout(std::time::Duration::from_secs(2), reader.next())
            .await
            .expect("the first next() must not stall on a buffered continuation")
            .expect("no protocol fault");
        match event {
            Some(WsEvent::Text(text)) => assert_eq!(text, "hello"),
            other => panic!("expected the whole text on the first next(), got {other:?}"),
        }
    }

    /// Two whole messages buffered in one write drain on two `next()` calls without a network read.
    #[tokio::test]
    async fn buffered_whole_messages_drain_without_the_network() {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let mut reader = WsReader::new(server, test_cfg(), None, Arc::new(AtomicU64::new(0)));
        let mut bytes = client_frame(true, 0x1, b"one");
        bytes.extend(client_frame(true, 0x1, b"two"));
        client.write_all(&bytes).await.expect("one write of both messages");
        for expected in ["one", "two"] {
            let event = tokio::time::timeout(std::time::Duration::from_secs(2), reader.next())
                .await.expect("no stall").expect("no fault");
            match event {
                Some(WsEvent::Text(text)) => assert_eq!(text, expected),
                other => panic!("expected {expected}, got {other:?}"),
            }
        }
    }
}