//! The tunnel client against the fake Hub and the fake DSH: the hello is the plugin Host's
//! and advertises the tunnel capability (the fake Hub admits it exactly as the real one does),
//! an HTTP stream passes through with the official cookie and the loopback Origin, a WebSocket
//! upgrade stream relays both ways and every ending closes the stream once, ping is answered
//! with pong, the gate reconnects with a fresh hello after the Hub closes, text frames after
//! tunnel-ready are ignored, every stream dies with the tunnel, credit is granted as bodies
//! are consumed, a close mid-body aborts the request, the limits close streams with
//! `limit`, and a WebSocket message over one frame reaches the Hub as `data-more` pieces closed
//! by one `data` frame (never a cut message), while a Hub that announced no `maxMessageBytes`
//! gets none and a message is held until it fits one frame.

mod common;

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use common::{FakeDsh, TOKEN, hub::FromGate};
use common::hub::{FakeHub, Options, Tunnel};
use dsh_gate::cookie::{CookieMinter, TokenSource};
use dsh_gate::token::Listener;
use dsh_gate::tunnel::{TunnelClient, TunnelConfig, TunnelStop, device_from_identity};
use dsh_gate::upstream::Upstream;
use drc_client_core::identity::IdentityStore;
use page_tunnel::{CAPABILITY, CloseCode, Frame, OpenRequest, ResponseHead};
use serde_json::json;
use tokio::sync::{mpsc, watch};

/// A gate running the tunnel against the fakes, with its identity kept on disk.
struct Gate {
    _dir: tempfile::TempDir,
    shutdown: watch::Sender<bool>,
    task: tokio::task::JoinHandle<Result<(), TunnelStop>>,
}

impl Gate {
    async fn stop(self) -> Result<(), String> {
        let _ = self.shutdown.send(true);
        let joined = tokio::time::timeout(Duration::from_secs(5), self.task).await.expect("the gate stopped after shutdown");
        joined.expect("the task joined").map_err(|stop| stop.to_string())
    }
}

async fn start_gate(hub: &FakeHub, dsh: &FakeDsh) -> Gate {
    start_gate_with(hub, dsh, None).await
}

/// A gate whose control channel is `control` (what the binary's stdin lines become).
async fn start_gate_with(hub: &FakeHub, dsh: &FakeDsh, control: Option<mpsc::UnboundedReceiver<String>>) -> Gate {
    let dir = tempfile::tempdir().expect("a temp home");
    let identity = IdentityStore::open(dir.path()).expect("an identity store").load_or_create().expect("an identity");
    let cfg = TunnelConfig {
        hub_url: TunnelConfig::tunnel_url(&hub.url()).expect("a tunnel url"),
        device: device_from_identity(&identity, "office-pc").expect("a device"),
        caps: vec![CAPABILITY.to_owned()],
        capabilities: json!({"page-tunnel": "0"}),
        join: None,
    };
    let listener = Listener::parse(&dsh.addr.to_string()).expect("an authority");
    let minter = Arc::new(CookieMinter::new(listener.clone(), TokenSource::Fixed(TOKEN.to_owned())));
    let upstream = Arc::new(Upstream::new(listener, minter));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut client = TunnelClient::new(cfg, upstream, shutdown_rx);
    if let Some(control) = control {
        client = client.with_control(control);
    }
    let task = tokio::spawn(client.run());
    Gate { _dir: dir, shutdown: shutdown_tx, task }
}

/// An `open` with the headers a browser would send through the Hub (no connection header:
/// the Hub drops hop-by-hop headers; the upgrade is the header pair).
fn open(stream: u32, method: &str, path: &str, headers: &[(&str, &str)]) -> Frame {
    Frame::Open {
        stream: page_tunnel::StreamId::new(stream).unwrap(),
        request: OpenRequest { method: method.to_owned(), path: path.to_owned(), headers: headers.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect() },
    }
}

async fn head(tunnel: &Tunnel, status: u16) -> ResponseHead {
    loop {
        match tunnel.recv().await {
            // Credit for the request body is the gate's business and may interleave anywhere.
            Frame::Credit { .. } => continue,
            Frame::Head { head, .. } => {
                assert_eq!(head.status, status, "the head's status");
                return head;
            }
            other => panic!("expected a head and got {other:?}"),
        }
    }
}

/// Collect the data frames of a stream until its end; the body bytes.
async fn body_until_end(tunnel: &Tunnel) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        match tunnel.recv().await {
            Frame::Data { payload, .. } => out.extend_from_slice(&payload),
            Frame::End { .. } => return out,
            Frame::Credit { .. } => continue,
            other => panic!("expected data or end and got {other:?}"),
        }
    }
}

#[tokio::test]
async fn the_hello_is_the_plugin_hosts_and_advertises_the_tunnel_capability() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    // The fake Hub admitted the hello (parse_hello, the signature, caps) before this handle existed.
    assert_eq!(tunnel.hello["role"], "host");
    assert_eq!(tunnel.hello["t"], "hello");
    assert!(tunnel.hello["caps"].as_array().unwrap().contains(&json!(CAPABILITY)));
    assert!(tunnel.hello.get("origin").is_none(), "the tunnel upgrade carries no Origin");
    let page_tunnel::ConnectionMessage::Machine { id, name, capabilities } = tunnel.machine else { panic!("a machine announcement") };
    assert_eq!(id, tunnel.hello["deviceId"].as_str().unwrap());
    assert_eq!(name, "office-pc");
    assert_eq!(capabilities, json!({"page-tunnel": "0"}));
    assert_eq!(tunnel.announced, page_tunnel::ConnectionMessage::tunnel_ready());
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn an_http_stream_passes_through_with_the_official_cookie_and_the_loopback_origin() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    tunnel.send(open(7, "POST", "/api/echo?x=1", &[("host", "m1.hub.example"), ("origin", "https://m1.hub.example"), ("referer", "https://m1.hub.example/session/abc"), ("cookie", "hub_session=browser"), ("content-type", "application/json")])).await;
    tunnel.send(Frame::Data { stream: page_tunnel::StreamId::new(7).unwrap(), text: true, payload: Bytes::from_static(br#"{"a":1}"#) }).await;
    tunnel.send(Frame::End { stream: page_tunnel::StreamId::new(7).unwrap() }).await;

    let head = head(&tunnel, 200).await;
    let names: Vec<&str> = head.headers.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.contains(&"content-type"), "{names:?}");
    assert!(!names.iter().any(|name| name.eq_ignore_ascii_case("set-cookie")), "set-cookie never reaches the Hub");
    assert!(!names.iter().any(|name| name.eq_ignore_ascii_case("transfer-encoding")), "the Hub drops transfer-encoding itself; the gate does not send one");
    assert_eq!(body_until_end(&tunnel).await, br#"{"a":1}"#);
    let authority = dsh.authority();
    let seen = dsh.seen_on("/api/echo").await;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].host.as_deref(), Some(authority.as_str()));
    assert_eq!(seen[0].origin.as_deref(), Some(format!("http://{authority}").as_str()));
    assert_eq!(seen[0].referer.as_deref(), Some(format!("http://{authority}/session/abc").as_str()));
    let cookie = seen[0].cookie.as_deref().unwrap();
    assert!(cookie.starts_with(&format!("{}=", common::cookie_name(&authority))) && !cookie.contains("browser"), "the official cookie replaced the browser's: {cookie}");
    assert_eq!(seen[0].body, br#"{"a":1}"#);
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn a_websocket_upgrade_stream_relays_both_ways_and_every_ending_closes_once() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(3).unwrap();
    let upgrade = |stream: u32, key: &str| {
        open(stream, "GET", "/api/remote.mux", &[("host", "m1.hub.example"), ("upgrade", "websocket"), ("sec-websocket-key", key), ("sec-websocket-version", "13"), ("origin", "https://m1.hub.example")])
    };

    // The browser finishes: DSH's side closes and the Hub learns the stream is over.
    tunnel.send(upgrade(3, "dGhlIHNhbXBsZSBub25jZQ==")).await;
    let answer = head(&tunnel, 101).await;
    assert!(answer.headers.iter().any(|(name, value)| name == "sec-websocket-accept" && value == "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "DSH's accept for the browser's key travels unchanged: {:?}", answer.headers);
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"hello") }).await;
    assert_eq!(tunnel.recv().await, Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"echo:hello") });
    tunnel.send(Frame::End { stream: id }).await;
    assert!(matches!(tunnel.recv().await, Frame::Close { reason, .. } if reason.code == CloseCode::Aborted));

    // DSH closes with a code: the stream closes with that reason.
    tunnel.send(upgrade(4, "AQIDBAUGBwgJCgsMDQ4PEA==")).await;
    let id = page_tunnel::StreamId::new(4).unwrap();
    head(&tunnel, 101).await;
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"server-close") }).await;
    match tunnel.recv().await {
        Frame::Close { reason, .. } => {
            assert_eq!(reason.code, CloseCode::Aborted);
            assert!(reason.message.contains("4001"), "DSH's close code is in the reason: {}", reason.message);
        }
        other => panic!("expected a close and got {other:?}"),
    }

    // The Hub closes: DSH's side closes and no late close comes back.
    tunnel.send(upgrade(5, "AAAAAAAAAAAAAAAAAAAAAA==")).await;
    let id = page_tunnel::StreamId::new(5).unwrap();
    head(&tunnel, 101).await;
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"ping") }).await;
    assert_eq!(tunnel.recv().await, Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"echo:ping") });
    tunnel.send(Frame::Close { stream: id, reason: page_tunnel::CloseReason::new(CloseCode::Revoked, "the device lost its grant") }).await;
    // Nothing else for stream 5; a new stream works.
    tunnel.send(open(6, "GET", "/api/fixed", &[("host", "m1.hub.example")])).await;
    head(&tunnel, 200).await;
    assert_eq!(body_until_end(&tunnel).await, b"a fixed body of 32 bytes!!!!!!");
    let handshakes = dsh.ws_handshakes().await;
    assert_eq!(handshakes.len(), 3, "three upgrades reached DSH with the official cookie");
    assert_eq!(handshakes[0].get("sec-websocket-key").unwrap().to_str().unwrap(), "dGhlIHNhbXBsZSBub25jZQ==", "the browser's key reached DSH");
    gate.stop().await.unwrap();
}

/// The frames of one WebSocket stream as the Hub's browser side sees them: `data-more` pieces
/// joined, closed by the `data` frame that gives the kind. Collect until `count` messages are
/// whole and no piece is open; panics on anything else but credit. Every time the stream's
/// window runs dry the Hub grants `grant` more (as the real Hub does at half).
async fn ws_messages_granting(tunnel: &Tunnel, stream: u32, count: usize, grant: u32) -> Vec<(bool, Vec<u8>)> {
    let id = page_tunnel::StreamId::new(stream).unwrap();
    let mut out = Vec::new();
    let mut partial: Vec<u8> = Vec::new();
    let mut pieces = 0usize;
    let mut window = 1u64 << 20;
    while out.len() < count {
        let frame = tokio::time::timeout(Duration::from_secs(2), tunnel.recv()).await;
        let frame = match frame {
            Ok(frame) => frame,
            // The window is dry and the gate waits: grant, as the Hub does once half is used.
            Err(_) => {
                tunnel.send(Frame::Credit { stream: id, bytes: grant }).await;
                window += grant as u64;
                continue;
            }
        };
        match frame {
            Frame::Credit { .. } => continue,
            Frame::DataMore { stream, payload } if stream == id => {
                assert!(payload.len() <= 1 << 20, "a piece is within maxDataBytes");
                assert!(window >= payload.len() as u64, "a piece never exceeds the credit the gate has");
                window -= payload.len() as u64;
                partial.extend_from_slice(&payload);
                pieces += 1;
            }
            Frame::Data { stream, text, payload } if stream == id => {
                assert!(window >= payload.len() as u64, "the last piece never exceeds the credit the gate has");
                window -= payload.len() as u64;
                partial.extend_from_slice(&payload);
                out.push((text, std::mem::take(&mut partial)));
            }
            other => panic!("expected a piece or a message and got {other:?}"),
        }
    }
    assert!(partial.is_empty(), "no piece is left open");
    // The first test wants the count; the others never get here.
    PIECES.with(|p| p.set(pieces));
    out
}

thread_local! {
    static PIECES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The next frame of a stream that must never carry a `data-more` piece: every frame before the
/// one wanted is asserted not to be one (credit may interleave).
async fn expect_close_with_limit(tunnel: &Tunnel, stream: u32) -> page_tunnel::CloseReason {
    let id = page_tunnel::StreamId::new(stream).unwrap();
    loop {
        match tunnel.recv().await {
            Frame::Credit { .. } => continue,
            Frame::DataMore { stream, .. } => panic!("a data-more piece on stream {stream} of {id}: this Hub must never get one"),
            Frame::Close { reason, .. } => return reason,
            other => panic!("expected a limit close and got {other:?}"),
        }
    }
}

fn ws_open(stream: u32, n: u8) -> Frame {
    open(stream, "GET", "/api/remote.mux", &[("host", "m1.hub.example"), ("upgrade", "websocket"), ("sec-websocket-key", &base64_key(n)), ("sec-websocket-version", "13"), ("origin", "https://m1.hub.example")])
}

fn base64_key(n: u8) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode([n; 16])
}

#[tokio::test]
async fn a_websocket_message_over_one_frame_reaches_the_hub_as_data_more_pieces_closed_by_one_data_frame() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { max_message_bytes: Some(4 << 20), ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(7).unwrap();
    tunnel.send(ws_open(7, 1)).await;
    head(&tunnel, 101).await;
    // 3 MiB + 12345 bytes in 1 MiB frames: three pieces, then the last piece in the data frame.
    let size = 3 * (1 << 20) + 12345;
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from(format!("big:{size}")) }).await;
    let messages = ws_messages_granting(&tunnel, 7, 1, 1 << 20).await;
    assert_eq!(PIECES.with(|p| p.get()), 3, "three data-more pieces, then the last piece in the data frame");
    let (text, payload) = &messages[0];
    assert!(*text, "the kind of the whole message is the final frame's");
    assert_eq!(payload.len(), size, "the whole message, byte for byte");
    assert!(payload.iter().enumerate().all(|(i, b)| *b == b'a' + (i % 26) as u8), "not a byte moved");
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn a_message_the_credit_left_does_not_hold_goes_out_in_pieces_it_never_waits() {
    // Two 600 KiB messages back to back: the first leaves 424 KiB of the 1 MiB window, less than
    // the second. Waiting for the credit is no way out: the Hub grants credit when it receives a
    // frame and the window is at half, so a gate that waits above half with nothing sent waits for
    // nothing (the review of 2026-12-07). The second starts at once, as a piece within the credit.
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { max_message_bytes: Some(4 << 20), ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(9).unwrap();
    tunnel.send(ws_open(9, 2)).await;
    head(&tunnel, 101).await;
    // The first message goes whole: the credit covers it.
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"big:614400") }).await;
    let first = ws_messages_granting(&tunnel, 9, 1, 1 << 20).await;
    assert_eq!(first[0], (true, big_answer(614400)), "the first message, whole");
    // 424 KiB of credit left. The second 600 KiB message must start at once: a piece, within
    // the credit, well before any grant could be asked for (the helper would grant at 2 s).
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"big:614400") }).await;
    let started = tokio::time::Instant::now();
    let piece = tokio::time::timeout(Duration::from_millis(700), tunnel.recv()).await.expect("the second message starts without a grant");
    let Frame::DataMore { payload, .. } = piece else { panic!("a piece, not {piece:?}") };
    assert!(started.elapsed() < Duration::from_millis(700), "no wait for credit");
    assert_eq!(payload.len(), (1 << 20) - 614400, "the piece is exactly the credit left");
    assert_eq!(&payload[..8], &big_answer(614400)[..8], "it is the start of the second message");
    // The rest follows the grant the piece itself earns; the message joins whole.
    tunnel.send(Frame::Credit { stream: id, bytes: 1 << 20 }).await;
    let mut rest = ws_messages_granting(&tunnel, 9, 1, 1 << 20).await;
    let mut joined = payload.to_vec();
    joined.extend_from_slice(&rest.remove(0).1);
    assert_eq!(joined, big_answer(614400), "the second message is whole");
    gate.stop().await.unwrap();
}

/// The fake DSH's answer to `big:<bytes>`: that many bytes, each `a` plus its offset mod 26.
fn big_answer(size: usize) -> Vec<u8> {
    (0..size).map(|i| b'a' + (i % 26) as u8).collect()
}

#[tokio::test]
async fn against_a_hub_that_announced_no_max_message_bytes_no_piece_is_ever_sent() {
    // Such a Hub closes the whole tunnel on a data-more frame.
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { max_data_bytes: 64 * 1024, ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(8).unwrap();
    tunnel.send(ws_open(8, 2)).await;
    head(&tunnel, 101).await;
    // A message within one frame goes whole.
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"echo:hello") }).await;
    assert_eq!(tunnel.recv().await, Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"echo:echo:hello") });
    // One over a frame cannot go as a whole to this Hub: an explicit limit, never a cut, and no
    // piece before it.
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"big:70000") }).await;
    let reason = expect_close_with_limit(&tunnel, 8).await;
    assert_eq!(reason.code, CloseCode::Limit, "an explicit limit: {}", reason.message);
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn against_a_hub_that_announced_no_max_message_bytes_a_message_the_credit_does_not_hold_closes_with_limit() {
    // Nothing is split for such a Hub, and the credit could never grow while the gate holds the
    // message: the Hub grants credit when it receives a frame. An explicit limit, never a hang.
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(10).unwrap();
    tunnel.send(ws_open(10, 2)).await;
    head(&tunnel, 101).await;
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"big:614400") }).await;
    let first = ws_messages_granting(&tunnel, 10, 1, 1 << 20).await;
    assert_eq!(first[0].1.len(), 614400, "the first message, whole");
    // 600 KiB again: within one frame (1 MiB), over the 424 KiB of credit left.
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"big:614400") }).await;
    let reason = tokio::time::timeout(Duration::from_secs(2), expect_close_with_limit(&tunnel, 10)).await.expect("a close, not a wait");
    assert_eq!(reason.code, CloseCode::Limit, "an explicit limit: {}", reason.message);
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn a_message_over_max_message_bytes_closes_the_stream_with_limit() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { max_message_bytes: Some(128 * 1024), ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(9).unwrap();
    tunnel.send(ws_open(9, 3)).await;
    head(&tunnel, 101).await;
    tunnel.send(Frame::Data { stream: id, text: true, payload: Bytes::from_static(b"big:200000") }).await;
    let reason = expect_close_with_limit(&tunnel, 9).await;
    assert_eq!(reason.code, CloseCode::Limit, "an explicit limit: {}", reason.message);
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn a_refused_upgrade_relays_dshs_answer() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    tunnel.send(open(1, "GET", "/nowhere.mux", &[("host", "m1.hub.example"), ("upgrade", "websocket"), ("sec-websocket-key", "AQIDBAUGBwgJCgsMDQ4PEA=="), ("sec-websocket-version", "13")])).await;
    head(&tunnel, 404).await;
    assert!(matches!(tunnel.recv().await, Frame::End { .. }));
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn ping_is_answered_with_pong_and_text_frames_are_ignored() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { broadcast: true, ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    tunnel.send(Frame::Ping).await;
    assert_eq!(tunnel.recv().await, Frame::Pong);
    // A JSON ping (not the tunnel's heartbeat) is answered politely; other text is ignored.
    tunnel.send_text(r#"{"t":"ping"}"#.to_owned()).await;
    match tunnel.next_answering_pings().await {
        FromGate::Text(text) => assert_eq!(text, r#"{"t":"pong"}"#),
        other => panic!("expected the pong text and got {other:?}"),
    }
    tunnel.send_text(r#"{"t":"future.frame"}"#.to_owned()).await;
    tunnel.send(Frame::Ping).await;
    assert_eq!(tunnel.recv().await, Frame::Pong, "the unknown text did not disturb the tunnel");
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn the_gate_reconnects_with_a_fresh_hello_after_the_hub_closes() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { close_after_ready: 1, ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while hub.connections().await < 2 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(hub.connections().await >= 2, "the gate reconnected after the Hub closed the first tunnel");
    let tunnel = hub.next_tunnel().await;
    let nonces = hub.hello_nonces().await;
    assert_eq!(nonces.len(), 2, "two hellos reached the Hub");
    assert_ne!(nonces[0], nonces[1], "every connection signs a fresh nonce");
    tunnel.send(Frame::Ping).await;
    assert_eq!(tunnel.recv().await, Frame::Pong, "the second tunnel serves");
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn every_stream_dies_with_the_tunnel() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    tunnel.send(open(1, "GET", "/api/slow", &[("host", "m1.hub.example")])).await;
    head(&tunnel, 200).await;
    match tunnel.recv().await {
        Frame::Data { payload, .. } => assert_eq!(payload, Bytes::from_static(b"tick ")),
        other => panic!("expected the slow body's first chunk and got {other:?}"),
    }
    tunnel.close(1001, "the Hub goes away");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while dsh.slow_drops() == 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(dsh.slow_drops() >= 1, "the slow upstream body was cancelled with the tunnel");
    let _ = &tunnel;
    // The gate reconnects and serves a new stream.
    let tunnel = hub.next_tunnel().await;
    tunnel.send(open(1, "GET", "/api/fixed", &[("host", "m1.hub.example")])).await;
    head(&tunnel, 200).await;
    assert_eq!(body_until_end(&tunnel).await.len(), 30);
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn credit_is_granted_as_bodies_are_consumed_in_both_directions() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(1).unwrap();
    // 1.6 MiB up: more than the Hub's initial 1 MiB of credit, so the Hub waits for grants.
    let chunk = vec![b'x'; 64 * 1024];
    let total = 1_600 * 1024;
    tunnel.send(open(1, "POST", "/api/echo", &[("host", "m1.hub.example"), ("origin", "https://m1.hub.example"), ("content-type", "application/octet-stream")])).await;
    let mut sent = 0usize;
    let mut window: u64 = 1 << 20;
    let mut credit_frames = 0u32;
    while sent < total {
        if window == 0 {
            match tunnel.recv().await {
                Frame::Credit { bytes, .. } => {
                    credit_frames += 1;
                    window += bytes as u64;
                }
                other => panic!("expected credit and got {other:?}"),
            }
        }
        let n = chunk.len().min(total - sent).min(window as usize);
        tunnel.send(Frame::Data { stream: id, text: false, payload: Bytes::copy_from_slice(&chunk[..n]) }).await;
        sent += n;
        window -= n as u64;
    }
    tunnel.send(Frame::End { stream: id }).await;
    assert!(credit_frames >= 1, "the gate granted more credit as the request body was consumed");
    // 1.6 MiB down: the gate waits for the Hub's grants after its own 1 MiB.
    head(&tunnel, 200).await;
    let mut received = 0usize;
    let mut granted: u64 = 1 << 20;
    let mut my_window: u64 = 1 << 20;
    loop {
        match tunnel.recv().await {
            Frame::Data { payload, .. } => {
                received += payload.len();
                my_window -= payload.len() as u64;
                if my_window <= (1 << 19) {
                    let grant = (1 << 20) - my_window;
                    tunnel.send(Frame::Credit { stream: id, bytes: grant as u32 }).await;
                    granted += grant;
                    my_window += grant;
                }
            }
            Frame::End { .. } => break,
            other => panic!("expected data or end and got {other:?}"),
        }
    }
    assert_eq!(received, total, "the whole body came back within the credit flow");
    assert!(granted > 1 << 20, "the Hub had to grant credit for the gate to finish");
    let seen = dsh.seen_on("/api/echo").await;
    assert_eq!(seen[0].body.len(), total);
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn a_close_mid_body_aborts_the_request_and_the_tunnel_keeps_serving() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(9).unwrap();
    tunnel.send(open(9, "POST", "/api/echo", &[("host", "m1.hub.example"), ("origin", "https://m1.hub.example"), ("content-type", "application/octet-stream")])).await;
    tunnel.send(Frame::Data { stream: id, text: false, payload: Bytes::from_static(b"first piece") }).await;
    tunnel.send(Frame::Close { stream: id, reason: page_tunnel::CloseReason::new(CloseCode::Aborted, "the browser went away") }).await;
    // Another stream still works; the closed one never answers.
    tunnel.send(open(10, "GET", "/api/fixed", &[("host", "m1.hub.example")])).await;
    head(&tunnel, 200).await;
    assert_eq!(body_until_end(&tunnel).await.len(), 30);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout_at(deadline, tunnel.next()).await {
            Err(_) => break,
            Ok(FromGate::Frame(Frame::Ping)) => {}
            Ok(FromGate::Frame(Frame::Close { stream, .. })) if u32::from(stream) == 9 => {}
            Ok(frame) => panic!("nothing may come for stream 9 after its close, got {frame:?}"),
        }
    }
    assert_eq!(dsh.seen_on("/api/echo").await.len(), 0, "the aborted request never completed at DSH");
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn the_limits_close_streams_with_limit() {
    let dsh = FakeDsh::start().await;
    // 160 bytes lets the small open through and stops the one with a 200-byte header.
    let hub = FakeHub::start(Options { max_streams: 1, max_header_bytes: 160, ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    // An oversized open closes with limit, named by its stream.
    tunnel.send(open(1, "GET", "/api/fixed", &[("host", "m1.hub.example"), ("x-big", &"y".repeat(200))])).await;
    match tunnel.recv().await {
        Frame::Close { stream, reason } => {
            assert_eq!(u32::from(stream), 1);
            assert_eq!(reason.code, CloseCode::Limit);
        }
        other => panic!("expected a limit close and got {other:?}"),
    }
    // Over maxStreams: the first stream serves, the second closes with limit.
    tunnel.send(open(2, "GET", "/api/slow", &[("host", "m1.hub.example")])).await;
    head(&tunnel, 200).await;
    tunnel.send(open(3, "GET", "/api/fixed", &[("host", "m1.hub.example")])).await;
    match tunnel.recv().await {
        Frame::Close { stream, reason } => {
            assert_eq!(u32::from(stream), 3);
            assert_eq!(reason.code, CloseCode::Limit);
            assert!(reason.message.contains("maxStreams"), "{}", reason.message);
        }
        other => panic!("expected a limit close for the second stream and got {other:?}"),
    }
    // A malformed frame is ignored without disturbing the tunnel.
    tunnel.send_raw(vec![0xff, 0, 0, 0, 1, 0]).await;
    tunnel.send(Frame::Ping).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout_at(deadline, tunnel.next_answering_pings()).await {
            Ok(FromGate::Frame(Frame::Pong)) => break,
            Ok(FromGate::Frame(Frame::Data { .. })) => continue,
            other => panic!("expected a pong and got {other:?}"),
        }
    }
    gate.stop().await.unwrap();
}

#[tokio::test]
async fn a_large_download_follows_the_credit_and_the_tunnel_keeps_serving() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    let id = page_tunnel::StreamId::new(1).unwrap();
    tunnel.send(open(1, "GET", "/api/big", &[("host", "m1.hub.example")])).await;
    let head = head(&tunnel, 200).await;
    assert!(head.headers.iter().any(|(name, value)| name == "content-length" && value == &(6 << 20).to_string()), "{:?}", head.headers);
    // The browser side grants back in small steps: about 24 grants for this body.
    let mut received = 0usize;
    let mut my_window: u64 = 1 << 20;
    let mut grants = 0usize;
    let mut other_opened = false;
    let mut other_head = false;
    let mut other = Vec::new();
    let mut buffer: Vec<u8> = Vec::new();
    let mut ended = [false; 2];
    while !(ended[0] && ended[1]) {
        match tunnel.recv().await {
            Frame::Data { stream, payload, .. } => {
                if u32::from(stream) == 2 {
                    other.extend_from_slice(&payload);
                    continue;
                }
                assert_eq!(stream, id);
                received += payload.len();
                buffer.extend_from_slice(&payload);
                my_window -= payload.len() as u64;
                if my_window <= (1 << 19) {
                    let grant = (1 << 20) - my_window;
                    tunnel.send(Frame::Credit { stream: id, bytes: grant as u32 }).await;
                    grants += 1;
                    my_window += grant;
                }
                // Halfway through, another stream must still be served: the serve loop is
                // not stuck on this stream's inbound queue.
                if received >= 3 << 20 && !other_opened {
                    other_opened = true;
                    tunnel.send(open(2, "GET", "/api/fixed", &[("host", "m1.hub.example")])).await;
                }
            }
            Frame::Head { stream, head } => {
                assert_eq!((u32::from(stream), head.status), (2, 200), "the other stream's head interleaves");
                other_head = true;
            }
            Frame::End { stream } => {
                if u32::from(stream) == 2 {
                    assert!(other_head);
                    ended[1] = true;
                } else {
                    assert_eq!(stream, id);
                    assert!(other_opened, "the other stream was opened during the download");
                    ended[0] = true;
                }
            }
            other => panic!("expected data and got {other:?}"),
        }
    }
    assert!(grants > 4, "more credit grants than the stream's inbound queue holds: {grants}");
    assert!(buffer.iter().all(|&byte| byte == b'z') && buffer.len() == 6 << 20, "the whole body arrived unchanged");
    assert_eq!(other, b"a fixed body of 32 bytes!!!!!!");
    gate.stop().await.unwrap();
}

/// The Hub's `access-revoked` (mutual revocation, the evening decision of 2026-12-03) and
/// `machine-confirmed` are logged and nothing else changes: the tunnel keeps serving.
#[tokio::test]
async fn access_revoked_and_machine_confirmed_are_logged_and_the_tunnel_stays() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    tunnel.send_text(r#"{"t":"access-revoked","account":"7","name":"liam"}"#.to_owned()).await;
    tunnel.send_text(r#"{"t":"machine-confirmed","grantExpiresAtMs":null}"#.to_owned()).await;
    tunnel.send(Frame::Ping).await;
    assert_eq!(tunnel.recv().await, Frame::Pong, "the tunnel stays up after the notes");
    tunnel.send(open(7, "GET", "/api/fixed", &[("host", "m1.hub.example")])).await;
    head(&tunnel, 200).await;
    body_until_end(&tunnel).await;
    gate.stop().await.unwrap();
}

/// 1008 `machine_revoked` is terminal: the client stops with `MachineRevoked`, and no second
/// connection reaches the Hub (the backoff would have reconnected by then).
#[tokio::test]
async fn a_machine_revoked_close_is_terminal_and_the_gate_never_reconnects() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { revoke_after_ready: true, ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let joined = tokio::time::timeout(Duration::from_secs(10), gate.task).await.expect("the gate stops within the wait").expect("the task joined");
    match joined {
        Err(TunnelStop::MachineRevoked(reason)) => assert!(reason.contains("machine_revoked"), "{reason}"),
        other => panic!("expected MachineRevoked and got {:?}", other.map(|_| ())),
    }
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(hub.connections().await, 1, "no reconnect after the revoke");
    let _ = gate.shutdown.send(true);
}

/// 1013 `store_unavailable` (the Hub's account store did not answer the hello) is not terminal:
/// the gate tries again with a fresh hello and is served once the Hub admits it (R4 of the
/// 2026-12-04 flow review).
#[tokio::test]
async fn a_store_unavailable_close_is_try_again_and_the_gate_reconnects() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { store_unavailable_first: 1, ..Options::default() }).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = tokio::time::timeout(Duration::from_secs(10), hub.next_tunnel()).await.expect("the second connection is served within the wait");
    assert_eq!(hub.connections().await, 2, "one deferred hello, then the served one");
    tunnel.send(Frame::Ping).await;
    assert_eq!(tunnel.recv().await, Frame::Pong, "the tunnel after the retry serves");
    gate.stop().await.unwrap();
}

/// 1008 `machine_left` (the Hub agreeing to the gate's `machine-leave`) is terminal alike.
#[tokio::test]
async fn a_machine_left_close_is_terminal() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let gate = start_gate(&hub, &dsh).await;
    let tunnel = hub.next_tunnel().await;
    tunnel.close(1008, "machine_left: the machine left this Hub");
    let joined = tokio::time::timeout(Duration::from_secs(10), gate.task).await.expect("the gate stops within the wait").expect("the task joined");
    match joined {
        Err(TunnelStop::MachineLeft(reason)) => assert!(reason.contains("machine_left"), "{reason}"),
        other => panic!("expected MachineLeft and got {:?}", other.map(|_| ())),
    }
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(hub.connections().await, 1, "no reconnect after the leave");
    let _ = gate.shutdown.send(true);
}

/// The control channel: a `revoke-access` asked while the tunnel is up reaches the Hub at once,
/// and one asked while the tunnel is down is the first thing on the next tunnel (C24 of the
/// local simulation).
#[tokio::test]
async fn control_frames_reach_the_hub_and_one_asked_while_down_goes_first_at_the_next_tunnel() {
    let dsh = FakeDsh::start().await;
    // The first tunnel is closed by the Hub right after tunnel-ready; the second serves.
    let hub = FakeHub::start(Options { close_after_ready: 1, ..Options::default() }).await;
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let gate = start_gate_with(&hub, &dsh, Some(control_rx)).await;
    // The fake hands the test a tunnel only from the second connection on (the first is closed
    // right after tunnel-ready and never handed over).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while hub.connections().await < 1 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(hub.connections().await, 1, "the first connection reached the Hub");
    // The gate noticed the close within milliseconds and waits its 1 s backoff before it
    // reconnects: the tunnel is down now.
    tokio::time::sleep(Duration::from_millis(300)).await;
    control_tx.send(r#"{"t":"revoke-access","account":"7"}"#.to_owned()).expect("the gate listens");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while hub.connections().await < 2 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(hub.connections().await, 2, "the gate reconnected");
    let second = hub.next_tunnel().await;
    match second.next().await {
        FromGate::Text(text) => assert_eq!(text, r#"{"t":"revoke-access","account":"7"}"#, "the queued frame goes first"),
        other => panic!("expected the queued text and got {other:?}"),
    }
    // Asked while the tunnel is up: sent at once (the heartbeat's first ping may come first).
    control_tx.send(r#"{"t":"machine-leave"}"#.to_owned()).expect("the gate listens");
    match second.next_answering_pings().await {
        FromGate::Text(text) => assert_eq!(text, r#"{"t":"machine-leave"}"#),
        other => panic!("expected the leave text and got {other:?}"),
    }
    second.close(1008, "machine_left: the machine left this Hub");
    let joined = tokio::time::timeout(Duration::from_secs(10), gate.task).await.expect("the gate stops").expect("the task joined");
    assert!(matches!(joined, Err(TunnelStop::MachineLeft(_))), "{joined:?}");
}
