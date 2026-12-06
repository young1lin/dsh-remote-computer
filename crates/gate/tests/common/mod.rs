//! A fake DSH on loopback for the gate's tests, with the behaviors the real one has where the
//! gate depends on them: the official page is behind a cookie that only the launch url mints
//! (the cookie name derives from the Host the mint was asked with), the POST APIs answer 403
//! to a foreign Origin, and the multiplexer is a WebSocket that wants the cookie.
//!
//! Routes: `/` (mint or page), `/api/echo` (POST, Origin checked, body echoed),
//! `/api/fixed` (content-length), `/api/chunked` (streamed), `/api/broken` (headers, then a
//! body error), `/api/slow` (endless, counted on drop), `/api/login` (sets a cookie),
//! `/api/remote.mux` (WebSocket echo; the text `server-close` makes it close with 4001).
//!
//! Every request is recorded in `FakeDsh::seen` with the headers the rewrite rules touch.

//! The fakes of the integration tests: a DSH on axum with the cookie, Origin and WebSocket
//! behaviour the gate must satisfy, plus the raw-socket and client helpers. Each test binary
//! uses a different subset, so unused items are expected.
#![allow(dead_code)]

//! The fake Hub of the tunnel tests is in `hub.rs`.
pub mod hub;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response as AxumResponse};
use axum::routing::{get, post};
use base64::Engine;
use bytes::{Bytes, BytesMut};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::time::sleep;

/// The launch token of the fake: the value of `?token=` that mints the cookie.
pub const TOKEN: &str = "fake-launch-token-0123456789abcdefGHIJ";

/// What the fake saw of one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub host: Option<String>,
    pub origin: Option<String>,
    pub referer: Option<String>,
    pub cookie: Option<String>,
    pub content_length: Option<String>,
    pub transfer_encoding: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Default)]
struct Shared {
    seen: Mutex<Vec<Seen>>,
    mints: AtomicUsize,
    /// The one valid cookie value; a rotation drops it.
    cookie: Mutex<Option<String>>,
    ws_handshakes: Mutex<Vec<HeaderMap>>,
    slow_drops: Arc<AtomicUsize>,
    echo_calls: AtomicUsize,
}

/// The running fake.
#[derive(Clone)]
pub struct FakeDsh {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
}

impl FakeDsh {
    /// Start the fake on a free loopback port.
    pub async fn start() -> FakeDsh {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a loopback listener");
        let addr = listener.local_addr().expect("the bound address");
        let shared = Arc::new(Shared::default());
        let app = Router::new()
            .route("/", get(root))
            .route("/api/echo", post(echo))
            .route("/api/fixed", get(fixed))
            .route("/api/chunked", get(chunked))
            .route("/api/broken", get(broken))
            .route("/api/slow", get(slow))
            .route("/api/big", get(big))
            .route("/api/login", get(login))
            .route("/api/remote.mux", get(mux))
            .with_state(shared.clone());
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                eprintln!("fake dsh: server ended: {e}");
            }
        });
        FakeDsh { addr, shared }
    }

    /// The authority the gate must put in Host and Origin.
    pub fn authority(&self) -> String {
        self.addr.to_string()
    }

    /// The launch line DSH prints.
    pub fn launch_line(&self) -> String {
        format!("dsh web: http://{}/?token={TOKEN}", self.authority())
    }

    /// Every request so far.
    pub async fn seen(&self) -> Vec<Seen> {
        self.shared.seen.lock().await.clone()
    }

    /// The requests to one path so far.
    pub async fn seen_on(&self, path: &str) -> Vec<Seen> {
        self.seen().await.into_iter().filter(|seen| seen.path == path).collect()
    }

    pub fn mints(&self) -> usize {
        self.shared.mints.load(Ordering::SeqCst)
    }

    /// The cookie value a browser must hold now.
    pub async fn cookie_value(&self) -> String {
        self.shared.cookie.lock().await.clone().expect("the cookie was minted")
    }

    /// Invalidate the current cookie: the next request without a fresh mint is a 401.
    pub async fn rotate_cookie(&self) {
        *self.shared.cookie.lock().await = None;
    }

    pub async fn ws_handshakes(&self) -> Vec<HeaderMap> {
        self.shared.ws_handshakes.lock().await.clone()
    }

    /// How many slow bodies were dropped (the gate cancelled them).
    pub fn slow_drops(&self) -> usize {
        self.shared.slow_drops.load(Ordering::SeqCst)
    }

    /// Requests to `/api/echo` so far.
    pub fn echo_calls(&self) -> usize {
        self.shared.echo_calls.load(Ordering::SeqCst)
    }
}

type SharedState = Arc<Shared>;

/// The cookie name DSH derives from the Host the mint was asked with.
pub fn cookie_name(authority: &str) -> String {
    format!("dsh-auth-{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(authority.as_bytes())))
}

async fn record(state: &SharedState, method: &str, path: &str, headers: &HeaderMap, body: &[u8]) {
    let get = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    state.seen.lock().await.push(Seen {
        method: method.to_owned(),
        path: path.to_owned(),
        host: get("host"),
        origin: get("origin"),
        referer: get("referer"),
        cookie: get("cookie"),
        content_length: get("content-length"),
        transfer_encoding: get("transfer-encoding"),
        body: body.to_vec(),
    });
}

/// Whether the request carries the official cookie pair as it stands now (a rotation
/// invalidates the old value).
fn has_cookie(headers: &HeaderMap, authority: &str, current: Option<&str>) -> bool {
    let Some(current) = current else { return false };
    let want = format!("{}={current}", cookie_name(authority));
    let Some(cookie) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) else { return false };
    cookie.split(';').any(|pair| pair.trim() == want)
}

async fn root(State(state): State<SharedState>, Query(query): Query<Vec<(String, String)>>, headers: HeaderMap) -> AxumResponse {
    let authority = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    if let Some((_, token)) = query.iter().find(|(key, _)| key == "token") {
        if token != TOKEN {
            return (StatusCode::FORBIDDEN, "bad token").into_response();
        }
        let value = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 16]>());
        *state.cookie.lock().await = Some(value.clone());
        state.mints.fetch_add(1, Ordering::SeqCst);
        record(&state, "GET", "/?token=<mint>", &headers, &[]).await;
        let mut response = AxumResponse::new(Body::empty());
        *response.status_mut() = StatusCode::SEE_OTHER;
        response.headers_mut().insert(header::LOCATION, "/".parse().unwrap());
        response.headers_mut().insert(
            header::SET_COOKIE,
            axum::http::HeaderValue::from_str(&format!("{}={value}; Max-Age=86400; Path=/; HttpOnly; SameSite=Strict", cookie_name(&authority))).expect("a cookie header"),
        );
        return response;
    }
    let current = state.cookie.lock().await.clone();
    let valid = has_cookie(&headers, &authority, current.as_deref());
    record(&state, "GET", "/", &headers, &[]).await;
    if !valid {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], "<!doctype html><title>DSH</title><div id=\"root\"></div>").into_response()
}

async fn echo(State(state): State<SharedState>, request: Request) -> AxumResponse {
    state.echo_calls.fetch_add(1, Ordering::SeqCst);
    let (parts, body) = request.into_parts();
    let bytes = body.collect().await.map(|c| c.to_bytes()).unwrap_or_default();
    record(&state, parts.method.as_str(), parts.uri.path(), &parts.headers, &bytes).await;
    let authority = parts.headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let current = state.cookie.lock().await.clone();
    if !has_cookie(&parts.headers, &authority, current.as_deref()) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    let expected = format!("http://{authority}");
    match parts.headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(origin) if origin == expected => {}
        _ => return (StatusCode::FORBIDDEN, json!({"error": "forbidden origin"}).to_string()).into_response(),
    }
    let content_type = parts.headers.get(header::CONTENT_TYPE).cloned().unwrap_or_else(|| header::HeaderValue::from_static("application/octet-stream"));
    ([(header::CONTENT_TYPE, content_type)], bytes.to_vec()).into_response()
}

async fn fixed(State(state): State<SharedState>, request: Request) -> AxumResponse {
    record(&state, request.method().as_str(), request.uri().path(), request.headers(), &[]).await;
    ([(header::CONTENT_TYPE, "text/plain")], "a fixed body of 32 bytes!!!!!!").into_response()
}

/// A 6 MiB body with a content-length: more credit grants than a stream's inbound queue holds.
async fn big() -> AxumResponse {
    ([(header::CONTENT_TYPE, "application/octet-stream")], vec![b'z'; 6 << 20]).into_response()
}

fn chunks(parts: &'static [&'static [u8]]) -> Body {
    let queue: VecDeque<Result<Bytes, std::io::Error>> = parts.iter().map(|part| Ok(Bytes::from_static(part))).collect();
    Body::from_stream(futures_util::stream::unfold(queue, |mut queue| async move { queue.pop_front().map(|next| (next, queue)) }))
}

async fn chunked(State(state): State<SharedState>, request: Request) -> AxumResponse {
    record(&state, request.method().as_str(), request.uri().path(), request.headers(), &[]).await;
    ([(header::CONTENT_TYPE, header::HeaderValue::from_static("text/plain"))], chunks(&[b"chunk-one-", b"chunk-two-", b"chunk-three"])).into_response()
}

async fn broken(State(state): State<SharedState>, request: Request) -> AxumResponse {
    record(&state, request.method().as_str(), request.uri().path(), request.headers(), &[]).await;
    // The first chunk goes out (the pause lets the server flush head and chunk, as Node does
    // write by write), then the body fails.
    let stream = futures_util::stream::unfold(0usize, |step| async move {
        match step {
            0 => Some((Ok(Bytes::from_static(b"partial body before the error")), 1)),
            _ => {
                sleep(Duration::from_millis(100)).await;
                Some((Err(std::io::Error::other("the fake DSH broke mid-body")), 2))
            }
        }
    });
    // An explicit content-length makes the cut visible: fewer bytes arrive than promised.
    let mut response = AxumResponse::new(Body::from_stream(stream));
    response.headers_mut().insert(header::CONTENT_LENGTH, header::HeaderValue::from_static("58"));
    response
}

/// Counts the drop of the endless body it guards.
struct DropGuard(Arc<AtomicUsize>);

impl Drop for DropGuard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

async fn slow(State(state): State<SharedState>, request: Request) -> AxumResponse {
    record(&state, request.method().as_str(), request.uri().path(), request.headers(), &[]).await;
    let guard = DropGuard(state.slow_drops.clone());
    let stream = futures_util::stream::unfold(guard, |guard| async move {
        sleep(Duration::from_millis(50)).await;
        Some((Ok::<_, std::io::Error>(Bytes::from_static(b"tick ")), guard))
    });
    let mut response = AxumResponse::new(Body::from_stream(stream));
    response.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("text/plain"));
    response
}

async fn login(State(state): State<SharedState>, request: Request) -> AxumResponse {
    record(&state, request.method().as_str(), request.uri().path(), request.headers(), &[]).await;
    ([(header::SET_COOKIE, header::HeaderValue::from_static("other=1; Path=/"))], "logged in").into_response()
}

async fn mux(State(state): State<SharedState>, ws: WebSocketUpgrade, headers: HeaderMap) -> AxumResponse {
    let authority = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let current = state.cookie.lock().await.clone();
    if !has_cookie(&headers, &authority, current.as_deref()) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    state.ws_handshakes.lock().await.push(headers.clone());
    // DSH's own reader cap (16 MiB): the fake answers messages over one data frame too.
    ws.protocols(["dsh.v1"]).max_message_size(16 * 1024 * 1024).max_frame_size(16 * 1024 * 1024).on_upgrade(mux_session)
}

async fn mux_session(mut socket: WebSocket) {
    while let Some(Ok(message)) = socket.recv().await {
        match message {
            Message::Text(text) if text == "server-close" => {
                let _ = socket.send(Message::Close(Some(CloseFrame { code: 4001, reason: "fake DSH closes".into() }))).await;
                return;
            }
            // `big:<bytes>`: answer ONE text message of that many bytes, each its offset
            // mod 26 as a letter (the test checks the whole came back as one message). A message
            // over one data frame reaches the Hub as `data-more` pieces closed by one `data` frame.
            Message::Text(text) if text.starts_with("big:") => {
                let size: usize = text["big:".len()..].parse().expect("big:<bytes>");
                let payload: Vec<u8> = (0..size).map(|i| b'a' + (i % 26) as u8).collect();
                let answer = String::from_utf8(payload).expect("letters are ASCII");
                if socket.send(Message::Text(answer.into())).await.is_err() {
                    return;
                }
            }
            Message::Text(text) => {
                if socket.send(Message::Text(format!("echo:{text}").into())).await.is_err() {
                    return;
                }
            }
            Message::Binary(bytes) => {
                if socket.send(Message::Binary(bytes)).await.is_err() {
                    return;
                }
            }
            Message::Close(_) => return,
            _ => {}
        }
    }
}

/// The answer of a raw HTTP/1.1 exchange, read to the end of the connection.
#[derive(Debug)]
pub struct Raw {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Whether the body ended as its framing promised (false: the connection was destroyed
    /// before the announced bytes arrived).
    pub complete: bool,
}

impl Raw {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

/// Send `request` (head and body as text) and read the answer to the end of the connection.
pub async fn raw(addr: SocketAddr, request: &str) -> Raw {
    let mut io = TcpStream::connect(addr).await.expect("connect to the proxy");
    io.write_all(request.as_bytes()).await.expect("write the request");
    let mut bytes = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        match tokio::time::timeout(Duration::from_secs(5), io.read(&mut buf)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => bytes.extend_from_slice(&buf[..n]),
            Ok(Err(e)) => panic!("read the answer: {e}"),
        }
    }
    parse_raw(&bytes)
}

fn parse_raw(bytes: &[u8]) -> Raw {
    let head_end = bytes.windows(4).position(|w| w == b"\r\n\r\n").expect("a head");
    let head = String::from_utf8_lossy(&bytes[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status: u16 = status_line.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let headers: Vec<(String, String)> =
        lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned())).collect();
    let mut body = &bytes[head_end + 4..];
    let chunked = headers.iter().any(|(name, value)| name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked"));
    if chunked {
        let mut out = BytesMut::new();
        let complete = decode_chunked(body, &mut out);
        return Raw { status, headers, body: out.to_vec(), complete };
    }
    let complete;
    if let Some(len) = headers.iter().find(|(name, _)| name == "content-length").and_then(|(_, value)| value.parse::<usize>().ok()) {
        complete = body.len() >= len;
        body = &body[..len.min(body.len())];
    } else {
        complete = true;
    }
    Raw { status, headers, body: body.to_vec(), complete }
}

/// Decode chunked bytes appended to `out`; true when the terminating chunk was seen.
fn decode_chunked(mut rest: &[u8], out: &mut BytesMut) -> bool {
    loop {
        let Some(line_end) = rest.windows(2).position(|w| w == b"\r\n") else { return false };
        let size_line = String::from_utf8_lossy(&rest[..line_end]).to_string();
        let size_text = size_line.split(';').next().unwrap_or_default().trim().to_owned();
        let Ok(size) = usize::from_str_radix(&size_text, 16) else { return false };
        rest = &rest[line_end + 2..];
        if size == 0 {
            return true;
        }
        if rest.len() < size {
            out.extend_from_slice(rest);
            return false;
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size..];
        if rest.starts_with(b"\r\n") {
            rest = &rest[2..];
        }
    }
}

/// One request through a throw-away hyper client: the status, headers and body.
pub async fn fetch(_proxy: SocketAddr, request: http::Request<Full<Bytes>>) -> (StatusCode, HeaderMap, Bytes) {
    let client: Client<HttpConnector, Full<Bytes>> = Client::builder(TokioExecutor::new()).build_http();
    let mut response = client.request(request).await.expect("the proxy answered");
    let bytes = response.body_mut().collect().await.expect("a complete body").to_bytes();
    let status = response.status();
    (status, std::mem::take(response.headers_mut()), bytes)
}

/// A GET request for `path` with the browser's typical headers.
pub fn get_request(addr: SocketAddr, path: &str) -> http::Request<Full<Bytes>> {
    http::Request::builder().uri(format!("http://{addr}{path}")).header(header::HOST, "m1.localhost:3093").body(Full::new(Bytes::new())).expect("a request")
}

/// A POST request with the browser's typical headers.
pub fn post_request(addr: SocketAddr, path: &str, body: &'static str) -> http::Request<Full<Bytes>> {
    http::Request::builder()
        .method("POST")
        .uri(format!("http://{addr}{path}"))
        .header(header::HOST, "m1.localhost:3093")
        .header(header::ORIGIN, "https://m1.hub.example")
        .header(header::REFERER, "https://m1.hub.example/session/abc?tab=1")
        .header(header::COOKIE, "hub_session=browser-side")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from_static(body.as_bytes())))
        .expect("a request")
}

/// Run the proxy over the fake for the duration of `work`; the proxy stops afterwards.
pub async fn with_proxy<R, F>(upstream: SocketAddr, token: &str, work: impl FnOnce(SocketAddr) -> F) -> R
where
    F: std::future::Future<Output = R>,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a loopback listener");
    let addr = listener.local_addr().expect("the bound address");
    let listener_of_dsh = dsh_gate::token::Listener::parse(&upstream.to_string()).expect("an authority");
    let minter = Arc::new(dsh_gate::cookie::CookieMinter::new(listener_of_dsh.clone(), dsh_gate::cookie::TokenSource::Fixed(token.to_owned())));
    let proxy = dsh_gate::proxy::Proxy::new(Arc::new(dsh_gate::upstream::Upstream::new(listener_of_dsh, minter)));
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let _ = proxy.serve(listener, async {
            let _ = stop_rx.await;
        }).await;
    });
    let result = work(addr).await;
    let _ = stop_tx.send(());
    let _ = server.await;
    result
}

/// A WebSocket client to the proxy (no cookie: the gate adds the official one).
pub async fn ws_connect(addr: SocketAddr, path: &str) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let (socket, response) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}")).await.expect("the upgrade");
    assert_eq!(response.status(), 101, "the proxy answered the upgrade");
    socket
}

