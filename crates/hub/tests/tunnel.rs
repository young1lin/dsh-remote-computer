//! page-tunnel/0, the Hub side (docs/implement/hub-tunnel-v0-2026-12-03.md), against real
//! PostgreSQL and run only when DRC_PG_URL is set (environment or ../../.env): a fake gate (a raw
//! WebSocket client speaking page-tunnel/0 through the page-tunnel crate, granting credit as data
//! arrives) in front of a fake DSH (an axum app with an HTML page, a POST echo, slow chunked
//! bodies, an endless body and a WebSocket echo), and a fake browser (the router in-process over
//! tower::oneshot, and a raw WebSocket client on a machine's path). Cases: an HTTP page streams
//! through with its status, headers and chunks, and the Hub adds none of its own; a request body
//! reaches the gate under the stream credit; a WebSocket echoes in both directions; no session
//! is 401; no access is 403; an offline machine is 503; a revoked access closes the live streams
//! with revoked and the next request is access_revoked; over maxStreams the gate is told limit
//! and the browser gets 503 machine_busy; a second tunnel for a machine replaces the first; a
//! gate that stops answering pings is closed; only a gate's hello opens /tunnel; the codec's
//! golden vectors decode here too; GET /api/v0/machines lists the granted machines with their
//! enter URL. The hand-off to a machine's page (the final plan of 2026-12-03: a machine lives
//! under /m/<machine-id>/ on the Hub's own origin): the enter route answers 303 with a one-time
//! ticket under the public origin (401 without a session, 403 without access, 503 offline); the
//! page root redeems it once into a cookie of that path and the ticket leaves the address bar;
//! a relayed request and a WebSocket upgrade pass with that cookie; the Hub's cookie alone is
//! 401 on a machine's page; a ticket used twice or expired is refused; entering again under
//! another session replaces the cookie; an ended session (a logout, or the account's password
//! changed from another session) fails the machine cookie and closes its streams.
//!
//! The message pieces of the contract of 2026-12-07, on a tunnel whose data frame is 4096
//! bytes: `tunnel-ready` announces `maxMessageBytes`, and the fake gate sends a WebSocket
//! message of the fake DSH that does not fit one frame as `data-more` pieces closed by a `data`
//! frame; the browser gets the whole as ONE message, text or binary by the final frame's text
//! bit, with a multi-byte character cut by a piece boundary arriving whole; a gate that sends
//! the pieces past the cap sees the Hub close the stream with `limit` and the browser gets
//! nothing of the message; an HTTP stream given pieces delivers them as the body.
//!
//! The browser hop's permessage-deflate (the record of 2026-12-07): a raw-TCP browser that
//! speaks the extension independently of the Hub's codec proves the negotiation, the compressed
//! greeting on the wire (RSV1, smaller than the text), binary and small text left uncompressed,
//! the browser's own compressed message inflated and echoed, pieces joined before compression,
//! and the protocol faults (unmasked, orphan continuation, an inflation past the cap) closed
//! with their codes.
//!
//! The Hub's own router and the fake DSH run on loopback ports of this process; every row the
//! tests write is deleted at the end (the grants cascade with the account).

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{
    body::{to_bytes, Body, BodyDataStream},
    extract::ws::WebSocketUpgrade,
    http::{header, HeaderMap, HeaderName, Request, StatusCode},
    response::Response,
    routing::{get, post},
    Router,
};
use base64::Engine;
use bytes::Bytes;
use dsh_remote_hub::{
    accounts::{Accounts, PasswordPolicy},
    audit::{self, kind, Actor, Event},
    conn::{ConnConfig, SESSION_HELLO_REFUSED},
    dotenv,
    hub::{Admission, Hub, CLOSE_ADMISSION, CLOSE_REPLACED},
    hub_events,
    machine_grants,
    router::{router, AppState, PublicOrigin},
    sessions,
    machine_join,
    store::Store,
    totp,
    traffic::Traffic,
    traffic_store,
    tunnel::{
        CLOSE_MESSAGE_OVER_LIMIT, MACHINE_COOKIE_NAME, TunnelConfig, TunnelState,
    },
};
use dsh_remote_hub::proofs::{SIGN_IN_WINDOW_MS, SINGLE_USE_WINDOW_MS, TRUSTED_WINDOW_MS};
use ed25519_dalek::{Signer, SigningKey};
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress};
use futures_util::{SinkExt, StreamExt};
use page_tunnel::{CloseCode, CloseReason, ConnectionMessage, Credit, Frame, FrameType, OpenRequest, StreamId, DEFAULT_INITIAL_CREDIT, DEFAULT_MAX_DATA_BYTES, DEFAULT_MAX_MESSAGE_BYTES};
use serde_json::{json, Value};
use sqlx::postgres::PgPool;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message as WsMessage};
use tower::ServiceExt;

/// The key the test stores seal authenticator secrets under: one key for every store of a
/// test, as a Hub and its command line share one key file.
fn test_key() -> dsh_remote_hub::sealed::Sealer {
    dsh_remote_hub::sealed::Sealer::new(&[7; dsh_remote_hub::sealed::KEY_BYTES])
}

const PASSWORD: &str = "correct horse battery staple";
/// The browser's address: the loopback, which is also the peer a real socket of this rig's
/// listener has (the browser's WebSocket goes over one), so the enter and its proof, the
/// relayed page and the page's WebSocket are one device to the Hub.
const PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40000);
/// Another address the same browser never has: the enter and its proof are bound to one IP.
const PEER2: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)), 40000);
const ORIGIN: &str = "http://127.0.0.1:50590";
const WAIT: Duration = Duration::from_secs(10);
/// The `room` member a gate's hello carries: a fixed value the Hub only verifies inside the
/// signature (page-tunnel/0).
const HELLO_ROOM: &str = "Home";
/// The most a test body may hold (the credit case uploads more than one stream credit).
const MOST: usize = 8 << 20;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type WsSink = futures_util::stream::SplitSink<Ws, WsMessage>;
type WsStream = futures_util::stream::SplitStream<Ws>;

struct Rig {
    app: Router,
    hub: Arc<Hub>,
    admin: PgPool,
    /// The account store (the same instance the router holds).
    accounts: Arc<Accounts>,
    /// The rig's clock; the login helper moves it one authenticator step at a time.
    now: Arc<AtomicU64>,
    /// The account's two-step sign-in secret (base32), for the codes the login helper sends.
    secret: Mutex<String>,
    name: String,
    /// The machine id the fake gate announces; its page lives under `/m/<machine>/`.
    machine: String,
    /// The fake DSH: called in-process for HTTP, served on a port for its WebSocket.
    dsh: Router,
    /// The base `ws://` address of the fake DSH's WebSocket; a stream's task appends the
    /// browser's path, as the gate dials the path the browser asked for.
    dsh_ws: String,
    /// The loopback address the Hub's router is served on.
    addr: SocketAddr,
    /// The Hub session cookie of the last `enter`: a browser that follows the redirect
    /// carries it, and the redemption requires it (the design of 2026-12-03, section 3).
    last_enter_cookie: Mutex<Option<String>>,
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
}

/// The data frame of the piece tests' tunnel (`maxDataBytes`). The Hub's `/tunnel` socket takes
/// no message larger than that (`router.rs`), so it must hold a hello, an `open` and a `head`;
/// 4096 does, and a greeting of a few KiB more still needs several pieces.
const PIECE_DATA: usize = 4096;
/// The length of both greetings: four pieces of `PIECE_DATA` and a last piece of 3664 bytes.
const GREETING_LEN: usize = 20_000;

/// The greeting of `/ws-big`: 20,000 bytes of ASCII, more than the 4096-byte data frame of the
/// piece tests' tunnel, and so four `data-more` pieces and a final `data` frame.
fn ascii_greeting() -> String {
    (0..GREETING_LEN).map(|i| char::from(b'a' + (i % 26) as u8)).collect()
}

/// The greeting of `/ws-utf8`: 20,000 bytes too, an `a`, 9999 `é` and an `a`. The first piece
/// boundary of 4096 bytes falls between the two bytes of an `é` (byte 4095 is its first), so a
/// receiver judging a piece alone would take the whole message for binary.
fn utf8_greeting() -> String {
    let mut text = String::from("a");
    text.push_str(&"é".repeat(9_999));
    text.push('a');
    text
}

/// The WebSocket echo of the fake DSH, which sends `greeting` first when given: once as a text,
/// then the same bytes as a binary.
async fn echo_websocket(upgrade: WebSocketUpgrade, greeting: Option<String>) -> Response {
    upgrade
        .on_upgrade(move |socket| async move {
            let (mut sink, mut stream) = socket.split();
            // axum's own message type here: this is the DSH side, not a test client.
            if let Some(greeting) = greeting {
                use axum::extract::ws::Message as DshMessage;
                let binary = DshMessage::binary(greeting.as_bytes().to_vec());
                if sink.send(DshMessage::text(greeting)).await.is_err() || sink.send(binary).await.is_err() {
                    return;
                }
            }
            while let Some(Ok(message)) = stream.next().await {
                if sink.send(message).await.is_err() {
                    break;
                }
            }
        })
}

/// The fake DSH: a page, an echo that reports what it saw, slow chunks, an endless body and a
/// WebSocket echo (plain, or greeting first: `/ws-big` in ASCII, `/ws-utf8` with `é`). Its
/// answers carry a `set-cookie` and no Hub header, so the tests can prove the Hub drops the
/// first and adds none of its own.
fn fake_dsh() -> Router {
    let chunks = || async {
        let stream = futures_util::stream::iter(["first<", "second>", "third"]).map(Ok::<_, Infallible>).then(|chunk| async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            chunk.map(Bytes::from)
        });
        ([(header::CONTENT_TYPE, "text/plain")], Body::from_stream(stream))
    };
    let endless = || async {
        let stream = futures_util::stream::unfold(0u32, |n| async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            Some((Ok::<_, Infallible>(Bytes::from_static(b"tick\n")), n + 1))
        });
        ([(header::CONTENT_TYPE, "text/plain")], Body::from_stream(stream))
    };
    Router::new()
        .route(
            "/",
            get(|| async {
                ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::HeaderName::from_static("x-dsh-page"), "1"), (header::SET_COOKIE, "dsh_auth=owner-secret; Path=/; HttpOnly")], "<!doctype html><html><head><title>DSH</title></head><body>official page</body></html>")
            }),
        )
        .route(
            "/echo",
            post(|method: axum::http::Method, uri: axum::http::Uri, headers: HeaderMap, body: Bytes| async move {
                let saw = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or("none").to_owned();
                Response::builder()
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .header("x-saw-method", method.as_str())
                    .header("x-saw-path", uri.path())
                    .header("x-saw-query", uri.query().unwrap_or(""))
                    .header("x-saw-cookie", saw("cookie"))
                    .header("x-saw-origin", saw("origin"))
                    .header("x-saw-host", saw("host"))
                    .header(header::SET_COOKIE, "dsh_auth=owner-secret; Path=/; HttpOnly")
                    .body(Body::from(body))
                    .expect("static headers are valid")
            }),
        )
        .route("/chunks", get(chunks))
        .route("/never-ends", get(endless))
        .route("/ws", get(|upgrade: WebSocketUpgrade| echo_websocket(upgrade, None)))
        .route("/ws-big", get(|upgrade: WebSocketUpgrade| echo_websocket(upgrade, Some(ascii_greeting()))))
        .route("/ws-utf8", get(|upgrade: WebSocketUpgrade| echo_websocket(upgrade, Some(utf8_greeting()))))
        // The session channel: the only relayed WebSocket the Hub compresses. The query picks the
        // greeting (utf8 for the piece-boundary test), so a query string is exercised here too.
        .route("/api/remote.mux", get(|upgrade: WebSocketUpgrade, uri: axum::http::Uri| async move {
            let greeting = match uri.query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("greeting="))) {
                Some("utf8") => Some(utf8_greeting()),
                Some("ascii") => Some(ascii_greeting()),
                _ => None,
            };
            echo_websocket(upgrade, greeting).await
        }))
        // The Hub streams a body of any length under the tunnel's credit; the fake DSH must not
        // impose axum's default 2 MiB limit of its own on the echo route (a layer wraps the
        // routes added before it).
        .layer(axum::extract::DefaultBodyLimit::disable())
}

/// A PostgreSQL-backed Hub in open admission mode (the fake gate's hello proves nothing, like
/// any Host's), the full router served on a loopback port so that upgrades run for real, an
/// account of its own, the fake DSH, and the grants listener of the Hub binary; None
/// (after a note) when DRC_PG_URL is unset.
async fn rig(tag: &str, config: TunnelConfig) -> Option<Rig> {
    let Some(pg) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("skipped: DRC_PG_URL is not set (in-memory Hub)");
        return None;
    };
    let store = Store::connect(&pg).await.expect("connect + migrate");
    let pool = store.pool().expect("a connected store has a pool").clone();
    // Three connections at most: the rig's own queries, and the LISTEN of the grant listener.
    // The suite's rigs run in parallel against one server of 100 connections, with the Hubs
    // beside them, so every idle connection of a rig is one another rig cannot get.
    let admin = sqlx::postgres::PgPoolOptions::new().max_connections(3).connect(&pg).await.unwrap();
    let now = Arc::new(AtomicU64::new(1_700_000_000_000));
    let clock = {
        let now = now.clone();
        Arc::new(move || now.load(Ordering::SeqCst)) as dsh_remote_hub::hub::Clock
    };
    let hub = Arc::new(Hub::with_clock_and_store(clock.clone(), store));
    hub.set_admission(Admission::Open);
    let accounts = Arc::new(Accounts::new(pool, PasswordPolicy::TEST, clock).with_secrets(test_key()));
    accounts.end_sessions_through(hub.clone());
    let name = format!("{tag}-{}-{}", std::process::id(), nanos() % 1_000_000_000);
    accounts.add(&name).await.expect("add the account");
    accounts.set_password(&name, PASSWORD).await.expect("set the password (the Hub command line's fallback)");
    // The owner's rule of 2026-12-03: opening a machine needs two-step sign-in on for the
    // account, so the rig's account turns it on (a pending secret, verified with the code of the
    // rig's clock); a test that wants the refusals turns it off with `totp_off`.
    let account_id = sqlx::query_scalar::<_, i64>("SELECT id FROM accounts WHERE name = $1").bind(&name).fetch_one(&admin).await.unwrap();
    let setup = accounts.totp_setup(account_id).await.expect("a pending secret");
    accounts.totp_verify(account_id, &totp::code(&setup.secret, now.load(Ordering::SeqCst)).expect("the secret is base32")).await.expect("two-step sign-in on");
    let secret = Mutex::new(setup.secret);
    let tunnel = TunnelState { config };
    let state = AppState { hub: hub.clone(), conn: ConnConfig::default(), origin: PublicOrigin::parse(ORIGIN).unwrap(), accounts: Some(accounts.clone()), tunnel };
    let app = router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind a loopback port");
    let addr = listener.local_addr().expect("the bound address");
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served.into_make_service_with_connect_info::<SocketAddr>()).await.expect("the Hub serves") });
    let dsh = fake_dsh();
    let dsh_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind a loopback port");
    let dsh_addr = dsh_listener.local_addr().expect("the bound address");
    let served = dsh.clone();
    tokio::spawn(async move { axum::serve(dsh_listener, served).await.expect("the fake DSH serves") });
    // As the Hub binary wires it: a grant change of the command line NOTIFYs and ends streams.
    let listener_hub = hub.clone();
    tokio::spawn(machine_grants::listen(admin.clone(), move |change| {
        listener_hub.tunnels().on_grant_change(change);
        let now = listener_hub.now_ms();
        if change.revoked {
            if !matches!(change.by.as_deref(), Some("web") | Some("machine")) {
                listener_hub.tunnels().revoke_presence(&change.machine_id, change.account_id, now);
            }
        } else {
            listener_hub.tunnels().bus().publish_text(change.account_id, json!({ "t": "presence.invalidate", "machineId": change.machine_id, "at": now }));
        }
    }));
    // The event-bus wiring the running Hub spawns (the rig drives the same lib functions):
    // the live traffic sampler and the shared expiry sweep (streams + bus connections).
    let sampler_hub = hub.clone();
    tokio::spawn(dsh_remote_hub::traffic_sampler::run(hub.tunnels().sampler(), hub.tunnels().bus(), move || sampler_hub.now_ms()));
    tokio::spawn(dsh_remote_hub::bus_ws::expiry_sweep(hub.clone(), Some(accounts.clone())));
    Some(Rig {
        app,
        hub,
        admin,
        accounts,
        now,
        secret,
        machine: format!("{name}-machine"),
        name,
        dsh,
        dsh_ws: format!("ws://{dsh_addr}"),
        addr,
        last_enter_cookie: Mutex::new(None),
    })
}

impl Rig {
    /// The Host header of the Hub's own origin (a machine's page lives under its path).
    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.addr.port())
    }

    /// The path of the machine's page: `path` (with its query) under `/m/<machine-id>`.
    fn page_path(&self, path: &str) -> String {
        let path = path.trim_start_matches('/');
        format!("/m/{}/{}", self.machine, path)
    }

    /// A browser request of the machine's page through the router in-process, carrying the
    /// machine cookie `cookie` (`None` for a stranger).
    async fn page(&self, method: &str, path: &str, cookie: Option<&str>, extra: &[(&str, String)], body: Vec<u8>) -> (StatusCode, HeaderMap, Bytes) {
        self.page_as(method, path, cookie.map(|cookie| format!("{MACHINE_COOKIE_NAME}={cookie}")).as_deref(), extra, body).await
    }

    /// A request of the machine's page with the `Cookie` header written out in full.
    async fn page_as(&self, method: &str, path: &str, cookie_header: Option<&str>, extra: &[(&str, String)], body: Vec<u8>) -> (StatusCode, HeaderMap, Bytes) {
        self.page_from(PEER, method, path, cookie_header, extra, body).await
    }

    /// A request whose path is written out exactly as it should reach the router (the Hub's own
    /// paths, the bare machine path, path tricks), through the router in-process.
    async fn page_raw(&self, path: &str, cookie: Option<&str>) -> (StatusCode, HeaderMap, Bytes) {
        self.page_from_raw(PEER, path, cookie.map(|cookie| format!("{MACHINE_COOKIE_NAME}={cookie}")).as_deref()).await
    }

    /// `page_raw` from the address `peer`.
    async fn page_from_raw(&self, peer: SocketAddr, path: &str, cookie_header: Option<&str>) -> (StatusCode, HeaderMap, Bytes) {
        self.page_from(peer, "GET", &format!("__raw__{path}"), cookie_header, &[], Vec::new()).await
    }

    /// `page_as` from the address `peer` (the router is told the peer through its extensions).
    async fn page_from(&self, peer: SocketAddr, method: &str, path: &str, cookie_header: Option<&str>, extra: &[(&str, String)], body: Vec<u8>) -> (StatusCode, HeaderMap, Bytes) {
        let uri = path.strip_prefix("__raw__").map(str::to_owned).unwrap_or_else(|| self.page_path(path));
        let mut builder = Request::builder().method(method).uri(uri).header(header::HOST, self.host());
        if let Some(cookie_header) = cookie_header {
            builder = builder.header(header::COOKIE, cookie_header);
        }
        for (name, value) in extra {
            builder = builder.header(*name, value);
        }
        let mut request = builder.body(Body::from(body)).expect("a plain request");
        request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        // Bounded, so a relay that stalls fails this test instead of holding the cargo lock.
        tokio::time::timeout(WAIT, async {
            let response = self.app.clone().oneshot(request).await.expect("the router answers");
            let status = response.status();
            let headers = response.headers().clone();
            let bytes = to_bytes(response.into_body(), MOST).await.expect("a bounded body");
            (status, headers, bytes)
        })
        .await
        .expect("the page answers within the wait")
    }

    /// The answer of an endless page as a stream, to watch it end (`path` under the machine's
    /// page).
    async fn page_stream(&self, path: &str, cookie: &str) -> (StatusCode, HeaderMap, BodyDataStream) {
        let mut request = Request::builder().uri(self.page_path(path)).header(header::HOST, self.host()).header(header::COOKIE, format!("{MACHINE_COOKIE_NAME}={cookie}")).body(Body::empty()).expect("a plain request");
        request.extensions_mut().insert(axum::extract::ConnectInfo(PEER));
        let response = tokio::time::timeout(WAIT, self.app.clone().oneshot(request)).await.expect("the head arrives within the wait").expect("the router answers");
        (response.status(), response.headers().clone(), response.into_body().into_data_stream())
    }

    /// The error code of a refusal (the JSON body's `error`).
    async fn refusal(&self, path: &str, cookie: Option<&str>) -> (StatusCode, String) {
        let (status, _, body) = self.page("GET", path, cookie, &[], Vec::new()).await;
        let json: Value = serde_json::from_slice(&body).unwrap_or_else(|e| panic!("the refusal is JSON: {e}; status={status} body={}", String::from_utf8_lossy(&body)));
        (status, json["error"].as_str().unwrap_or_default().to_owned())
    }

    /// `GET /api/v0/machines/<id>/enter` on the Hub's own Host (the Host a browser sends to
    /// reach this Hub's listener), with the Hub's cookie `hub_cookie` when given, as the web
    /// client's ask (a request that is no navigation): 204 when the navigation would pass, with no
    /// ticket and no proof taken; a refusal as JSON.
    async fn enter(&self, hub_cookie: Option<&str>) -> (StatusCode, HeaderMap, Bytes) {
        self.enter_from(PEER, hub_cookie, false).await
    }

    /// `enter` as the navigation the web client follows its ask with (`sec-fetch-mode: navigate`):
    /// 303 with the ticket, the proof taken; a refusal is 303 to the machine list.
    async fn enter_navigate(&self, hub_cookie: Option<&str>) -> (StatusCode, HeaderMap, Bytes) {
        self.enter_from(PEER, hub_cookie, true).await
    }

    /// `enter` from the address `peer`, as the navigation when `navigate`.
    async fn enter_from(&self, peer: SocketAddr, hub_cookie: Option<&str>, navigate: bool) -> (StatusCode, HeaderMap, Bytes) {
        *self.last_enter_cookie.lock().unwrap() = hub_cookie.map(str::to_owned);
        let mut builder = Request::builder().uri(format!("/api/v0/machines/{}/enter", self.machine)).header(header::HOST, format!("127.0.0.1:{}", self.addr.port()));
        if navigate {
            builder = builder.header("sec-fetch-mode", "navigate");
        }
        if let Some(hub_cookie) = hub_cookie {
            builder = builder.header(header::COOKIE, format!("{}={hub_cookie}", sessions::COOKIE_NAME));
        }
        let mut request = builder.body(Body::empty()).expect("a plain request");
        request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        let response = self.app.clone().oneshot(request).await.expect("the router answers");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), MOST).await.expect("a bounded body");
        (status, headers, bytes)
    }

    /// Follow the enter redirect as a browser would: `GET` its URL on the Host it names (or
    /// `host`), carrying `old` as the machine cookie when given.
    async fn redeem(&self, location: &str, old: Option<&str>, host: Option<&str>) -> (StatusCode, HeaderMap, Bytes) {
        self.redeem_from(PEER, location, old, host).await
    }

    /// `redeem` from the address `peer`, carrying the Hub session of the last `enter`.
    async fn redeem_from(&self, peer: SocketAddr, location: &str, old: Option<&str>, host: Option<&str>) -> (StatusCode, HeaderMap, Bytes) {
        let session = self.last_enter_cookie.lock().unwrap().clone();
        self.redeem_with(peer, location, old, host, session.as_deref()).await
    }

    /// `redeem` from the address `peer` with the Hub session cookie `hub_cookie` written out
    /// (`None`: no Hub session at all) and the machine cookie `old`.
    async fn redeem_with(&self, peer: SocketAddr, location: &str, old: Option<&str>, host: Option<&str>, hub_cookie: Option<&str>) -> (StatusCode, HeaderMap, Bytes) {
        let url: axum::http::Uri = location.parse().expect("an absolute URL");
        let host = host.map(str::to_owned).unwrap_or_else(|| match url.port_u16() {
            Some(port) => format!("{}:{port}", url.host().expect("the location's host")),
            None => url.host().expect("the location's host").to_owned(),
        });
        let path = url.path_and_query().map(|pq| pq.as_str().to_owned()).unwrap_or_else(|| "/".to_owned());
        let mut builder = Request::builder().uri(&path).header(header::HOST, host);
        let mut cookies = Vec::new();
        if let Some(hub_cookie) = hub_cookie {
            cookies.push(format!("{}={hub_cookie}", sessions::COOKIE_NAME));
        }
        if let Some(old) = old {
            cookies.push(format!("{MACHINE_COOKIE_NAME}={old}"));
        }
        if !cookies.is_empty() {
            builder = builder.header(header::COOKIE, cookies.join("; "));
        }
        let mut request = builder.body(Body::empty()).expect("a plain request");
        request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        let response = self.app.clone().oneshot(request).await.expect("the router answers");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), MOST).await.expect("a bounded body");
        (status, headers, bytes)
    }

    /// The machine cookie of a browser that holds the Hub's cookie `hub_cookie` and entered
    /// the machine: the 303 of the enter navigation, followed to the machine's Host, and the
    /// value of the cookie that sets.
    async fn machine_cookie(&self, hub_cookie: &str) -> String {
        set_cookie_value(&self.machine_set_cookie(hub_cookie).await)
    }

    /// `machine_cookie`, as the whole `Set-Cookie` header of the redemption.
    async fn machine_set_cookie(&self, hub_cookie: &str) -> String {
        self.proved(hub_cookie).await;
        let (status, headers, body) = self.enter_navigate(Some(hub_cookie)).await;
        let location = handed_over(status, &headers, &body);
        let (status, headers, body) = self.redeem(&location, None, None).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "the redemption redirects to the page root: {}", String::from_utf8_lossy(&body));
        headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie").to_owned()
    }

    /// The machine cookie of a browser of this account after `grant` on the machine.
    async fn signed_in(&self) -> String {
        let hub_cookie = self.cookie().await;
        self.grant().await;
        self.machine_cookie(&hub_cookie).await
    }

    /// The answer of `POST /api/v0/login` on the Hub's own Host to this body.
    async fn login(&self, body: Value) -> (StatusCode, Value) {
        let (status, json, _) = self.login_cookie(body).await;
        (status, json)
    }

    /// `login`, with the value of the session cookie it sets, if any.
    async fn login_cookie(&self, body: Value) -> (StatusCode, Value, Option<String>) {
        let mut request = Request::builder().method("POST").uri("/api/v0/login").header(header::HOST, "127.0.0.1:50590").header("x-drc", "1").body(Body::from(body.to_string())).expect("a plain request");
        request.extensions_mut().insert(axum::extract::ConnectInfo(PEER));
        let response = self.app.clone().oneshot(request).await.expect("the router answers");
        let status = response.status();
        let cookie = response.headers().get(header::SET_COOKIE).and_then(|value| value.to_str().ok()).map(set_cookie_value);
        let bytes = to_bytes(response.into_body(), 1 << 20).await.expect("a bounded body");
        let json = serde_json::from_slice::<Value>(&bytes).expect("JSON");
        (status, json, cookie)
    }

    /// The answer of a GET of the Hub's own API with the Hub's cookie `hub_cookie`.
    async fn hub_get(&self, path: &str, hub_cookie: &str) -> (StatusCode, Value) {
        self.hub_get_from(PEER, path, hub_cookie).await
    }

    /// `hub_get` from the address `peer`.
    async fn hub_get_from(&self, peer: SocketAddr, path: &str, hub_cookie: &str) -> (StatusCode, Value) {
        let mut request = Request::builder().uri(path).header(header::HOST, "127.0.0.1:50590").header(header::COOKIE, format!("{}={hub_cookie}", sessions::COOKIE_NAME)).body(Body::empty()).expect("a plain request");
        request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        let response = self.app.clone().oneshot(request).await.expect("the router answers");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.expect("a bounded body");
        let json = serde_json::from_slice::<Value>(&bytes).expect("JSON");
        (status, json)
    }

    /// The Hub's session cookie of a web login. Two-step sign-in is on for the rig's account:
    /// the clock moves one step first and the login carries that step's code, so a code is never
    /// replayed; with the factor off the code is ignored.
    async fn cookie(&self) -> String {
        self.login_with(PASSWORD).await
    }

    /// `cookie` with the password `password`.
    async fn login_with(&self, password: &str) -> String {
        self.now.fetch_add(totp::STEP_MS, Ordering::SeqCst);
        let code = totp::code(&self.secret.lock().unwrap(), self.now.load(Ordering::SeqCst)).expect("the secret is base32");
        let (status, body, cookie) = self.login_cookie(json!({ "account": self.name, "password": password, "totp": code })).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        cookie.expect("the session cookie")
    }
    /// `POST /api/v0/prove` with the code of the clock's next step, as the web client sends it
    /// (`remember` absent unless given): the owner's fresh proof (2026-12-03 20:05, refined at
    /// 20:45). The clock moves one step first, so the login's code is never replayed.
    async fn prove_from(&self, peer: SocketAddr, hub_cookie: &str, remember: Option<bool>) -> (StatusCode, Value) {
        self.now.fetch_add(totp::STEP_MS, Ordering::SeqCst);
        let code = totp::code(&self.secret.lock().unwrap(), self.now.load(Ordering::SeqCst)).expect("the secret is base32");
        let mut body = json!({ "code": code });
        if let Some(remember) = remember {
            body["remember"] = json!(remember);
        }
        let (status, body) = hub_post_from(self, peer, "/api/v0/prove", hub_cookie, body.to_string().into_bytes()).await;
        let json = serde_json::from_slice(&body).unwrap_or(Value::Null);
        (status, json)
    }

    /// `prove_from` from the rig's own address.
    async fn prove(&self, hub_cookie: &str, remember: Option<bool>) -> (StatusCode, Value) {
        self.prove_from(PEER, hub_cookie, remember).await
    }

    /// A trusted device (seven days for every gated action; owner decision of 2026-12-16),
    /// recorded: the enter route and giving up a machine take it from here.
    async fn proved(&self, hub_cookie: &str) {
        let (status, body) = self.prove(hub_cookie, Some(true)).await;
        assert_eq!((status, body["validForMs"].as_u64(), body["remember"].as_bool()), (StatusCode::OK, Some(TRUSTED_WINDOW_MS), Some(true)), "the proof: {body}");
    }

    /// Two-step sign-in off for the account (the secret forgotten).
    async fn totp_off(&self) {
        self.accounts.totp_disable(self.account_id().await).await.expect("two-step sign-in off");
    }

    /// Two-step sign-in on again: a pending secret verified with the code of the clock's step.
    async fn totp_on(&self) {
        let account_id = self.account_id().await;
        let setup = self.accounts.totp_setup(account_id).await.expect("a pending secret");
        self.accounts.totp_verify(account_id, &totp::code(&setup.secret, self.now.load(Ordering::SeqCst)).expect("the secret is base32")).await.expect("two-step sign-in on");
        *self.secret.lock().unwrap() = setup.secret;
    }

    async fn account_id(&self) -> i64 {
        sqlx::query_scalar("SELECT id FROM accounts WHERE name = $1").bind(&self.name).fetch_one(&self.admin).await.unwrap()
    }

    /// Grant the account on the machine through the table, as the Hub command line does.
    async fn grant(&self) {
        machine_grants::grant(&self.admin, &self.machine, self.account_id().await, Some("test"), None).await.expect("grant");
    }

    async fn cleanup(&self) {
        sqlx::query("DELETE FROM machine_grants WHERE machine_id = $1").bind(&self.machine).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM machines WHERE machine_id = $1").bind(&self.machine).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM traffic WHERE machine_id = $1").bind(&self.machine).execute(&self.admin).await.unwrap();
        // Every device id of a rig starts with its account name (its machine, the join tests'
        // other keys): the allowlist rows and the key pins are keyed by device id alone.
        let devices = format!("{}-%", self.name);
        sqlx::query("DELETE FROM device_allowlist WHERE device_id LIKE $1").bind(&devices).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM machine_grants WHERE machine_id LIKE $1").bind(format!("{}-join%", self.name)).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM device_keys WHERE device_id LIKE $1").bind(&devices).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM machine_join_tickets WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&self.name).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM account_sessions WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&self.name).execute(&self.admin).await.unwrap();
        // The rig's audit records (a tunnel that closes after this writes its offline record
        // late; the records name no account and are keyed by the rig's own device ids).
        sqlx::query("DELETE FROM audit_events WHERE machine_id LIKE $1 OR subject_account_id = (SELECT id FROM accounts WHERE name = $2) OR actor_account_id = (SELECT id FROM accounts WHERE name = $2)")
            .bind(&devices)
            .bind(&self.name)
            .execute(&self.admin)
            .await
            .unwrap();
        sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&self.name).execute(&self.admin).await.unwrap();
    }

    /// The audit records of the rig's machine and account, oldest first: kind, actor kind,
    /// actor account, subject account, machine and address.
    async fn audit(&self) -> Vec<(String, String, Option<i64>, Option<i64>, Option<String>, Option<String>)> {
        sqlx::query_as(
            "SELECT kind, actor_kind, actor_account_id, subject_account_id, machine_id, ip FROM audit_events              WHERE machine_id = $1 OR subject_account_id = (SELECT id FROM accounts WHERE name = $2) ORDER BY at, id",
        )
        .bind(&self.machine)
        .bind(&self.name)
        .fetch_all(&self.admin)
        .await
        .unwrap()
    }
}

/// Open a WebSocket to the Hub's served router at `path`, sending these headers on the
/// upgrade; the HTTP status (`101` when the socket opens) and the answer's headers.
async fn connect(addr: SocketAddr, path: &str, headers: &[(&'static str, String)]) -> Result<(Ws, u16, HeaderMap), u16> {
    let mut request = format!("ws://{addr}{path}").into_client_request().expect("a ws URL");
    for (name, value) in headers {
        request.headers_mut().insert(*name, value.parse().expect("a header value"));
    }
    match tokio_tungstenite::connect_async(request).await {
        Ok((ws, response)) => Ok((ws, response.status().as_u16(), HeaderMap::from_iter(response.headers().iter().map(|(name, value)| (name.clone(), value.clone()))))),
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => Err(response.status().as_u16()),
        Err(e) => panic!("the upgrade failed otherwise: {e}"),
    }
}

/// The next text frame whose `t` is `t`; other text frames are skipped.
async fn text_frame(stream: &mut WsStream, t: &str) -> Value {
    loop {
        match tokio::time::timeout(WAIT, stream.next()).await.expect("the Hub answers within the wait") {
            Some(Ok(WsMessage::Text(text))) => {
                let frame: Value = serde_json::from_str(text.as_str()).expect("a JSON frame");
                if frame["t"] == t {
                    return frame;
                }
                assert_ne!(frame["t"], "error", "the Hub refused: {frame}");
            }
            Some(Ok(WsMessage::Close(Some(frame)))) => panic!("the Hub closed the socket: {} {}", u16::from(frame.code), frame.reason),
            Some(Ok(_)) => {}
            Some(Err(e)) => panic!("the socket failed: {e}"),
            None => panic!("the socket ended"),
        }
    }
}

/// What the fake gate saw, for the assertions.
#[derive(Default)]
struct GateLog {
    opens: Mutex<Vec<(u32, OpenRequest)>>,
    closes: Mutex<Vec<(u32, CloseReason)>>,
    /// Streams whose answer the gate completed with `end`.
    ended: Mutex<Vec<u32>>,
    /// The text frames of the connection phase the Hub sent after `tunnel-ready`.
    texts: Mutex<Vec<String>>,
    /// The `data-more` pieces the gate sent: stream and bytes, in order (the contract of 2026-12-07).
    pieces: Mutex<Vec<(u32, usize)>>,
    /// The `data-more` frames the Hub sent: it never sends one (the contract of 2026-12-07).
    hub_pieces: Mutex<Vec<u32>>,
}

/// What the fake gate was told by the Hub's `tunnel-ready`, and what a test switches on while
/// it runs.
#[derive(Default)]
struct GateRules {
    /// The `maxDataBytes` the Hub announced: the most one frame of the gate may carry, so a
    /// longer message goes as pieces.
    max_data: usize,
    /// The `maxMessageBytes` the Hub announced: `None` is a Hub without the pieces, which a
    /// gate never sends a piece to.
    max_message: Option<u32>,
    /// Whether the loop answers the Hub's pings (0: a stuck gate).
    answering: AtomicU64,
    /// Send the pieces of a WebSocket message past `maxMessageBytes` anyway, which a gate of
    /// the contract never does: the Hub's own check is what the test proves.
    past_cap: AtomicBool,
    /// Send an HTTP body as `data-more` pieces, which the gates never do either: the Hub
    /// treats a piece on an HTTP stream as body bytes.
    http_body_in_pieces: AtomicBool,
}

/// The fake gate: its socket task and what it saw.
struct Gate {
    ready: ConnectionMessage,
    log: Arc<GateLog>,
    rules: Arc<GateRules>,
    /// Text frames a test wants the gate to send after `tunnel-ready` (`machine-leave`,
    /// `revoke-access`).
    outbox: mpsc::Sender<String>,
    task: tokio::task::JoinHandle<Option<(u16, String)>>,
}

impl Gate {
    fn closes(&self) -> Vec<(u32, CloseCode, String)> {
        self.log.closes.lock().unwrap().iter().map(|(stream, reason)| (*stream, reason.code, reason.message.clone())).collect()
    }

    /// Wait until a condition on the log holds (the gate works asynchronously).
    async fn until(&self, held: impl Fn(&GateLog) -> bool) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while !held(&self.log) {
            assert!(tokio::time::Instant::now() < deadline, "the gate did not see it in time: opens={} closes={:?}", self.log.opens.lock().unwrap().len(), self.closes());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Stop answering the Hub's pings while the socket stays open (a stuck gate).
    fn go_silent(&self) {
        self.rules.answering.store(0, Ordering::SeqCst);
    }

    /// Send the pieces of a WebSocket message past the announced `maxMessageBytes` (the
    /// contract of 2026-12-07 forbids it): the Hub must close the stream with `limit`.
    fn send_past_cap(&self) {
        self.rules.past_cap.store(true, Ordering::SeqCst);
    }

    /// Send an HTTP body as `data-more` pieces (the gates never do): the Hub must read them
    /// as body bytes.
    fn send_http_body_in_pieces(&self) {
        self.rules.http_body_in_pieces.store(true, Ordering::SeqCst);
    }

    /// The `data-more` pieces the gate sent so far: stream and bytes.
    fn pieces(&self) -> Vec<(u32, usize)> {
        self.log.pieces.lock().unwrap().clone()
    }

    /// Wait for the Hub to close the tunnel and return the close code and reason.
    async fn closed(&mut self) -> (u16, String) {
        let reason = tokio::time::timeout(WAIT, &mut self.task).await.expect("the Hub closes within the wait").expect("the task did not fail").expect("a close frame");
        reason
    }
}

/// Connect a fake gate for `rig.machine`: the hello (role host, the tunnel capability), the
/// welcome, the `machine` announcement, `tunnel-ready`; then serve streams until the Hub
/// closes the tunnel.
async fn connect_gate(rig: &Rig, headers: &[(&'static str, String)]) -> Result<Gate, u16> {
    let (ws, status, _) = connect(rig.addr, "/tunnel", headers).await?;
    assert_eq!(status, 101, "the /tunnel upgrade opens");
    let (sink, mut stream) = ws.split();
    let hello = json!({ "t": "hello", "role": "host", "deviceId": rig.machine, "name": rig.machine, "room": HELLO_ROOM, "caps": [page_tunnel::CAPABILITY] });
    let mut sink = sink;
    sink.send(WsMessage::text(hello.to_string())).await.expect("the hello is sent");
    text_frame(&mut stream, "welcome").await;
    let announced = ConnectionMessage::machine(rig.machine.clone(), "The fake gate's machine", json!({ "dsh": "test" }));
    sink.send(WsMessage::text(serde_json::to_string(&announced).expect("the machine frame serializes"))).await.expect("the machine frame is sent");
    let ready: ConnectionMessage = serde_json::from_value(text_frame(&mut stream, "tunnel-ready").await).expect("tunnel-ready parses");
    let log = Arc::new(GateLog::default());
    // The gate frames by the limits the Hub announced, and reads the negotiation of the message
    // pieces off the ready frame, as a real one does.
    let max_data = ready.limits().map_or(DEFAULT_MAX_DATA_BYTES, |limits| limits.max_data_bytes) as usize;
    let rules = Arc::new(GateRules { max_data, max_message: ready.max_message_bytes(), answering: AtomicU64::new(1), ..GateRules::default() });
    let (outbox, inbox) = mpsc::channel(8);
    let task = tokio::spawn(gate_loop(stream, sink, rig.dsh.clone(), rig.dsh_ws.clone(), log.clone(), rules.clone(), inbox));
    Ok(Gate { ready, log, rules, outbox, task })
}

/// The gate's main loop: the heartbeat, and every frame of the Hub demuxed to its stream.
async fn gate_loop(mut stream: WsStream, sink: WsSink, dsh: Router, dsh_ws: String, log: Arc<GateLog>, rules: Arc<GateRules>, mut inbox: mpsc::Receiver<String>) -> Option<(u16, String)> {
    let sink = Arc::new(tokio::sync::Mutex::new(sink));
    let mut streams: HashMap<u32, mpsc::Sender<Frame>> = HashMap::new();
    let mut cancels: HashMap<u32, oneshot::Sender<()>> = HashMap::new();
    let closed = loop {
        tokio::select! {
            text = inbox.recv() => {
                let Some(text) = text else { break None };
                if sink.lock().await.send(WsMessage::Text(text.into())).await.is_err() {
                    break Some((0u16, "socket error: the text frame was not sent".to_owned()));
                }
            }
            message = stream.next() => match message {
                None => break None,
                Some(Err(e)) => break Some((0u16, format!("socket error: {e}"))),
                Some(Ok(WsMessage::Close(frame))) => break frame.map(|frame| (u16::from(frame.code), frame.reason.to_string())),
                // The connection phase after tunnel-ready: the Hub's text frames are kept.
                Some(Ok(WsMessage::Text(text))) => log.texts.lock().unwrap().push(text.to_string()),
                // WebSocket-level ping/pong and raw frames.
                Some(Ok(WsMessage::Ping(_))) | Some(Ok(WsMessage::Pong(_))) | Some(Ok(WsMessage::Frame(_))) => {}
                Some(Ok(WsMessage::Binary(data))) => match page_tunnel::decode(&data) {
                    Ok(Frame::Ping) => {
                        if rules.answering.load(Ordering::SeqCst) == 0 {
                            continue;
                        }
                        send(&sink, Frame::Pong).await?;
                    }
                    Ok(Frame::Open { stream: id, request }) => {
                        let stream = id.get();
                        log.opens.lock().unwrap().push((stream, request.clone()));
                        let (tx, rx) = mpsc::channel(64);
                        streams.insert(stream, tx);
                        let (cancel, cancelled) = oneshot::channel();
                        cancels.insert(stream, cancel);
                        let (sink, log, dsh, dsh_ws, rules) = (sink.clone(), log.clone(), dsh.clone(), dsh_ws.clone(), rules.clone());
                        tokio::spawn(async move { serve_stream(id, request, rx, cancelled, sink, dsh, dsh_ws, log, rules).await });
                    }
                    Ok(Frame::Close { stream: id, reason }) => {
                        log.closes.lock().unwrap().push((id.get(), reason.clone()));
                        if let Some(tx) = streams.remove(&id.get()) {
                            let _ = tx.send(Frame::Close { stream: id, reason }).await;
                        }
                        cancels.remove(&id.get());
                    }
                    Ok(frame @ (Frame::Data { .. } | Frame::End { .. } | Frame::Credit { .. })) => {
                        let stream = frame.stream().map(StreamId::get).unwrap_or_default();
                        if let Some(tx) = streams.get(&stream) {
                            let _ = tx.send(frame).await;
                        }
                    }
                    // Only a gate sends pieces (the contract of 2026-12-07): one from the Hub is
                    // kept for the test to see, and goes to no stream.
                    Ok(Frame::DataMore { stream, .. }) => log.hub_pieces.lock().unwrap().push(stream.get()),
                    Ok(_) | Err(_) => {}
                },
            },
        }
    };
    for (_, cancel) in cancels {
        let _ = cancel.send(());
    }
    closed
}

/// Queue a frame on the gate's socket.
async fn send(sink: &tokio::sync::Mutex<WsSink>, frame: Frame) -> Option<()> {
    sink.lock().await.send(WsMessage::Binary(page_tunnel::encode(&frame))).await.ok()
}

/// Whether a stream task waits for the Hub's `close` after its answer.
enum Again {
    /// The answer ended with `end`: the Hub closes the stream once its browser side is done.
    ForClose,
    /// Nothing more comes (the tunnel ended, or the Hub or DSH already closed).
    No,
}

/// Serve one stream the Hub opened: an HTTP exchange with the fake DSH (in-process), or a
/// WebSocket bridged to the fake DSH (over its loopback port).
async fn serve_stream(stream: StreamId, request: OpenRequest, mut rx: mpsc::Receiver<Frame>, mut cancelled: oneshot::Receiver<()>, sink: Arc<tokio::sync::Mutex<WsSink>>, dsh: Router, dsh_ws: String, log: Arc<GateLog>, rules: Arc<GateRules>) {
    let upgrade = request.headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("upgrade") && value.eq_ignore_ascii_case("websocket"));
    let again = if upgrade { serve_websocket(stream, request, &mut rx, &mut cancelled, &sink, dsh_ws, &log, &rules).await } else { serve_http(stream, request, &mut rx, &mut cancelled, &sink, dsh, &log, &rules).await };
    if let Again::No = again {
        return;
    }
    // After `end` the Hub closes the stream when its browser side is done; the gate records it.
    tokio::select! {
        _ = &mut cancelled => {}
        frame = rx.recv() => if let Some(Frame::Close { stream, reason }) = frame {
            log.closes.lock().unwrap().push((stream.get(), reason));
        },
    }
}

/// An HTTP stream: the request body as it arrives (each chunk acknowledged with `credit`),
/// the exchange, the answer's head and body under the gate's sending credit, then `end`.
async fn serve_http(stream: StreamId, request: OpenRequest, rx: &mut mpsc::Receiver<Frame>, cancelled: &mut oneshot::Receiver<()>, sink: &Arc<tokio::sync::Mutex<WsSink>>, dsh: Router, log: &Arc<GateLog>, rules: &GateRules) -> Again {
    let mut body = Vec::new();
    loop {
        tokio::select! {
            _ = &mut *cancelled => return Again::No,
            frame = rx.recv() => match frame {
                None => return Again::No,
                Some(Frame::Close { .. }) => return Again::No,
                Some(Frame::Data { payload, .. }) => {
                    body.extend_from_slice(&payload);
                    if send(sink, Frame::Credit { stream, bytes: payload.len() as u32 }).await.is_none() {
                        return Again::No;
                    }
                }
                Some(Frame::End { .. }) => break,
                Some(_) => {}
            },
        }
    }
    let mut builder = Request::builder().method(request.method.as_str()).uri(request.path.as_str());
    for (name, value) in &request.headers {
        builder = builder.header(HeaderName::from_bytes(name.as_bytes()).expect("a header name"), value);
    }
    let answer = dsh.oneshot(builder.body(Body::from(body)).expect("a plain request")).await.expect("the fake DSH answers");
    let status = answer.status().as_u16();
    // The gate forwards everything it was answered (set-cookie included, for the Hub to drop).
    let headers = answer.headers().iter().filter_map(|(name, value)| value.to_str().ok().map(|value| (name.as_str().to_owned(), value.to_owned()))).collect::<Vec<_>>();
    if send(sink, Frame::Head { stream, head: page_tunnel::ResponseHead { status, headers } }).await.is_none() {
        return Again::No;
    }
    let mut credit = Credit::new(DEFAULT_INITIAL_CREDIT);
    let mut answer = answer.into_body().into_data_stream();
    while let Some(chunk) = answer.next().await {
        let chunk = chunk.expect("the fake DSH's body");
        // A frame is at most maxDataBytes: a larger chunk goes as several frames (a sender
        // that never split would wait forever for a window that cannot hold it).
        for piece in chunk.chunks(rules.max_data.max(1)) {
            // Told to, the gate sends the chunk as a piece and its last piece (the gates never
            // do: the Hub reads both as body bytes, the contract of 2026-12-07).
            let sent = if rules.http_body_in_pieces.load(Ordering::SeqCst) && piece.len() > 1 {
                send_pieces(stream, rx, cancelled, sink, &mut credit, false, piece, piece.len().div_ceil(2), log).await
            } else {
                send_credited(stream, rx, cancelled, sink, &mut credit, false, Bytes::copy_from_slice(piece), log).await
            };
            if !sent {
                return Again::No;
            }
        }
    }
    log.ended.lock().unwrap().push(stream.get());
    if send(sink, Frame::End { stream }).await.is_none() {
        return Again::No;
    }
    Again::ForClose
}

/// Send one piece (at most `maxDataBytes`) as a `data` frame under the stream's credit,
/// waiting when the gate's runs out.
async fn send_credited(stream: StreamId, rx: &mut mpsc::Receiver<Frame>, cancelled: &mut oneshot::Receiver<()>, sink: &Arc<tokio::sync::Mutex<WsSink>>, credit: &mut Credit, text: bool, chunk: Bytes, log: &Arc<GateLog>) -> bool {
    send_frame_credited(stream, rx, cancelled, sink, credit, Frame::Data { stream, text, payload: chunk }, log).await
}

/// Send one `data` or `data-more` frame under the stream's credit (a piece takes credit
/// exactly like data: the contract of 2026-12-07), waiting when the gate's runs out. A piece
/// is recorded for the assertions once its credit is taken.
async fn send_frame_credited(stream: StreamId, rx: &mut mpsc::Receiver<Frame>, cancelled: &mut oneshot::Receiver<()>, sink: &Arc<tokio::sync::Mutex<WsSink>>, credit: &mut Credit, frame: Frame, log: &Arc<GateLog>) -> bool {
    let bytes = match &frame {
        Frame::Data { payload, .. } | Frame::DataMore { payload, .. } => payload.len() as u64,
        _ => 0,
    };
    while credit.consume(bytes).is_err() {
        tokio::select! {
            _ = &mut *cancelled => return false,
            frame = rx.recv() => match frame {
                Some(Frame::Credit { bytes, .. }) => {
                    let _ = credit.grant(bytes);
                }
                Some(Frame::Close { stream, reason }) => {
                    let _ = (stream, reason);
                    return false;
                }
                _ => return false,
            },
        }
    }
    if let Frame::DataMore { payload, .. } = &frame {
        log.pieces.lock().unwrap().push((stream.get(), payload.len()));
    }
    send(sink, frame).await.is_some()
}

/// `chunk` as `data-more` pieces of at most `piece_bytes` each under the stream's credit, the
/// last piece an ordinary `data` frame carrying `text` (the contract of 2026-12-07: the last
/// piece of a message is a `data` frame, whose text bit decides the kind of the whole).
async fn send_pieces(stream: StreamId, rx: &mut mpsc::Receiver<Frame>, cancelled: &mut oneshot::Receiver<()>, sink: &Arc<tokio::sync::Mutex<WsSink>>, credit: &mut Credit, text: bool, chunk: &[u8], piece_bytes: usize, log: &Arc<GateLog>) -> bool {
    let pieces: Vec<&[u8]> = chunk.chunks(piece_bytes.max(1)).collect();
    let (last, pieces) = pieces.split_last().expect("a chunk has a piece");
    for piece in pieces {
        let payload = Bytes::copy_from_slice(piece);
        if !send_frame_credited(stream, rx, cancelled, sink, credit, Frame::DataMore { stream, payload }, log).await {
            return false;
        }
    }
    send_credited(stream, rx, cancelled, sink, credit, text, Bytes::copy_from_slice(last), log).await
}

/// One message of the fake DSH to the Hub, as a gate of the contract of 2026-12-07 sends it:
/// one `data` frame when it fits `maxDataBytes`; otherwise `data-more` pieces closed by a `data`
/// frame, which only a Hub that announced `maxMessageBytes` understands; past that cap, or
/// with no cap announced, the stream closes with `limit`. Told to send past the cap, it sends
/// the pieces anyway, and the Hub's own check is what closes the stream.
async fn send_message(stream: StreamId, rx: &mut mpsc::Receiver<Frame>, cancelled: &mut oneshot::Receiver<()>, sink: &Arc<tokio::sync::Mutex<WsSink>>, credit: &mut Credit, text: bool, chunk: Bytes, rules: &GateRules, log: &Arc<GateLog>) -> bool {
    let max_data = rules.max_data.max(1);
    if chunk.len() <= max_data {
        return send_credited(stream, rx, cancelled, sink, credit, text, chunk, log).await;
    }
    let over = rules.max_message.map_or(true, |cap| chunk.len() > cap as usize);
    if over && !rules.past_cap.load(Ordering::SeqCst) {
        // A gate never sends a piece to a Hub without the pieces (such a Hub closes the
        // tunnel on the unknown type), and never a message past the cap.
        send(sink, Frame::Close { stream, reason: CloseReason::new(CloseCode::Limit, "a WebSocket message over maxMessageBytes") }).await;
        return false;
    }
    send_pieces(stream, rx, cancelled, sink, credit, text, &chunk, max_data, log).await
}

/// A WebSocket stream: the handshake to the fake DSH with the browser's headers, on the
/// browser's path, the `head` of 101, then messages both ways: each of the browser's as `data`
/// frames with the text bit, each of DSH's as `data` frames or, when it does not fit one, as
/// `data-more` pieces closed by a `data` frame (the contract of 2026-12-07).
async fn serve_websocket(stream: StreamId, request: OpenRequest, rx: &mut mpsc::Receiver<Frame>, cancelled: &mut oneshot::Receiver<()>, sink: &Arc<tokio::sync::Mutex<WsSink>>, dsh_ws: String, log: &Arc<GateLog>, rules: &GateRules) -> Again {
    // The gate dials DSH on the browser's path WITH its query (the contract: DSH gets the rest
    // of the path and the query), so a mux channel's query reaches the fake DSH too.
    let path = request.path.as_str();
    let mut handshake = format!("{dsh_ws}{path}").into_client_request().expect("a ws URL");
    for (name, value) in &request.headers {
        // The handshake headers are tungstenite's to mint here (the real gate forwards the
        // browser's); what matters to the tests is what the fake DSH sees of the rest.
        if matches!(name.as_str(), "host" | "connection" | "upgrade" | "content-length") || name.starts_with("sec-websocket-") {
            continue;
        }
        handshake.headers_mut().insert(HeaderName::from_bytes(name.as_bytes()).expect("a header name"), value.parse().expect("a header value"));
    }
    let (socket, answer) = match tokio_tungstenite::connect_async(handshake).await {
        Ok(connected) => connected,
        Err(e) => {
            let status = match &e {
                tokio_tungstenite::tungstenite::Error::Http(response) => response.status().as_u16(),
                _ => 502,
            };
            let _ = send(sink, Frame::Head { stream, head: page_tunnel::ResponseHead { status, headers: Vec::new() } }).await;
            let _ = send(sink, Frame::End { stream }).await;
            log.ended.lock().unwrap().push(stream.get());
            return Again::No;
        }
    };
    let headers = answer.headers().get("sec-websocket-protocol").and_then(|value| value.to_str().ok()).map(|value| vec![("sec-websocket-protocol".to_owned(), value.to_owned())]).unwrap_or_default();
    if send(sink, Frame::Head { stream, head: page_tunnel::ResponseHead { status: answer.status().as_u16(), headers } }).await.is_none() {
        return Again::No;
    }
    let (mut dsh_sink, mut dsh) = socket.split();
    let mut credit = Credit::new(DEFAULT_INITIAL_CREDIT);
    let outcome = loop {
        tokio::select! {
            _ = &mut *cancelled => {
                let _ = dsh_sink.send(WsMessage::Close(None)).await;
                break Again::No;
            }
            from_dsh = dsh.next() => match from_dsh {
                Some(Ok(WsMessage::Text(text))) => {
                    if !send_message(stream, rx, cancelled, sink, &mut credit, true, Bytes::copy_from_slice(text.as_bytes()), rules, log).await {
                        break Again::No;
                    }
                }
                Some(Ok(WsMessage::Binary(data))) => {
                    if !send_message(stream, rx, cancelled, sink, &mut credit, false, data, rules, log).await {
                        break Again::No;
                    }
                }
                Some(Ok(WsMessage::Close(_))) | None => {
                    let _ = send(sink, Frame::Close { stream, reason: CloseReason::new(CloseCode::Aborted, "the fake DSH closed the WebSocket") }).await;
                    break Again::No;
                }
                Some(Ok(WsMessage::Ping(_))) | Some(Ok(WsMessage::Pong(_))) | Some(Ok(WsMessage::Frame(_))) => {}
                Some(Err(_)) => break Again::No,
            },
            from_hub = rx.recv() => match from_hub {
                Some(Frame::Data { text: true, payload, .. }) => {
                    let text = String::from_utf8(payload.to_vec()).expect("the text bit is honest");
                    if dsh_sink.send(WsMessage::text(text)).await.is_err() {
                        break Again::No;
                    }
                }
                Some(Frame::Data { text: false, payload, .. }) => {
                    if dsh_sink.send(WsMessage::binary(payload.to_vec())).await.is_err() {
                        break Again::No;
                    }
                }
                Some(Frame::Credit { bytes, .. }) => {
                    let _ = credit.grant(bytes);
                }
                Some(Frame::Close { stream, reason }) => {
                    log.closes.lock().unwrap().push((stream.get(), reason));
                    let _ = dsh_sink.send(WsMessage::Close(None)).await;
                    break Again::No;
                }
                Some(_) | None => break Again::No,
            },
        }
    };
    outcome
}

/// The Hub's close of a browser WebSocket (or of a refused tunnel socket).
async fn browser_close<S>(ws: &mut S) -> (u16, String)
where
    S: StreamExt + Unpin,
    S: futures_util::Stream<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>>,
{
    loop {
        match tokio::time::timeout(WAIT, ws.next()).await.expect("the Hub closes within the wait") {
            Some(Ok(WsMessage::Close(Some(frame)))) => return (u16::from(frame.code), frame.reason.to_string()),
            Some(Ok(_)) => {}
            Some(Err(e)) => panic!("the socket failed: {e:?}"),
            None => panic!("the socket ended without a close frame"),
        }
    }
}

/// The value of a `Set-Cookie` header.
/// The Location of an enter navigation that handed the page over: 303 with a ticket. A refused
/// navigation is a 303 as well (to the machine list), so the status alone does not tell them apart.
fn handed_over(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> String {
    let location = headers.get(header::LOCATION).and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned();
    assert!(status == StatusCode::SEE_OTHER && location.contains("?ticket="), "the navigation is handed the page: {status} {location:?} {}", String::from_utf8_lossy(body));
    location
}

fn set_cookie_value(header: &str) -> String {
    header.split(';').next().expect("the name=value pair").split_once('=').map(|(_, value)| value.to_owned()).expect("a value")
}

/// The attributes of a `Set-Cookie` header, lowercased.
fn set_cookie_attributes(header: &str) -> Vec<String> {
    header.split(';').skip(1).map(|part| part.trim().to_ascii_lowercase()).collect()
}

/// The `error` of a refusal's JSON body.
fn error_of(body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body).expect("the refusal is JSON")["error"].as_str().expect("an error code").to_owned()
}

/// A device identity key (a fixed seed per call), as `tests/admission.rs` builds one: a gate
/// signs its hello with it.
struct Key {
    signing: SigningKey,
    public: String,
}

impl Key {
    /// The raw 32-byte public key (the matching code binds it).
    fn bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    fn new(seed: u8) -> Self {
        let signing = SigningKey::from_bytes(&[seed; 32]);
        let public = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(signing.verifying_key().to_bytes());
        Self { signing, public }
    }

    /// A gate's signed hello of `device` (the tunnel capability, no account), with a join
    /// ticket when given.
    fn gate_hello(&self, device: &str, nonce: u8, ts: u64, ticket: Option<&str>) -> Value {
        self.signed_hello(device, nonce, ts, ticket, None)
    }

    /// [`Key::gate_hello`] with `session` as the sixth signed member `auth.session` (what a build
    /// of before 2026-12-05 could send; the Hub refuses it).
    fn signed_hello(&self, device: &str, nonce: u8, ts: u64, ticket: Option<&str>, session: Option<&str>) -> Value {
        let nonce = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([nonce; 32]);
        let statement = drc_protocol::hello_auth_statement_with_session(HELLO_ROOM, device, drc_protocol::Role::Host, &nonce, session, ts);
        let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(self.signing.sign(statement.as_bytes()).to_bytes());
        let mut hello = json!({ "t": "hello", "role": "host", "deviceId": device, "name": device, "room": HELLO_ROOM, "caps": [page_tunnel::CAPABILITY], "auth": { "keyId": "identity-1", "pub": self.public, "sig": sig, "ts": ts, "nonce": nonce } });
        if let Some(session) = session {
            hello["auth"]["session"] = json!(session);
        }
        if let Some(ticket) = ticket {
            hello["join"] = json!({ "ticket": ticket });
        }
        hello
    }
}

/// A browser WebSocket of the machine's page: the Host names the machine, the cookie rides
/// on the upgrade as the browser sends it.
async fn browser_ws(rig: &Rig, path: &str, cookie: &str) -> (Ws, u16) {
    let (ws, status, _) = browser_ws_answer(rig, path, cookie, &[]).await;
    (ws, status)
}

/// `browser_ws` with extra upgrade headers, and the headers of the Hub's answer.
async fn browser_ws_answer(rig: &Rig, path: &str, cookie: &str, extra: &[(&'static str, String)]) -> (Ws, u16, HeaderMap) {
    let mut headers = vec![("host", rig.host()), ("cookie", format!("{MACHINE_COOKIE_NAME}={cookie}"))];
    headers.extend_from_slice(extra);
    connect(rig.addr, &rig.page_path(path), &headers).await.expect("the upgrade opens")
}

/// The next message of a browser WebSocket.
async fn next_message(ws: &mut Ws) -> WsMessage {
    loop {
        match tokio::time::timeout(WAIT, ws.next()).await.expect("a message within the wait") {
            Some(Ok(message @ (WsMessage::Text(_) | WsMessage::Binary(_)))) => return message,
            Some(Ok(WsMessage::Close(frame))) => panic!("closed: {} {}", frame.as_ref().map_or(0, |f| u16::from(f.code)), frame.as_ref().map_or(String::new(), |f| f.reason.to_string())),
            Some(Ok(_)) => {}
            Some(Err(e)) => panic!("the socket failed: {e}"),
            None => panic!("the socket ended"),
        }
    }
}

#[tokio::test]
async fn an_http_page_streams_through_with_its_status_headers_and_chunks_and_the_hub_adds_nothing() {
    let Some(rig) = rig("tunnel-page", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    assert_eq!(gate.ready, ConnectionMessage::tunnel_ready_with(Some(DEFAULT_MAX_MESSAGE_BYTES)), "tunnel-ready carries the contract's defaults and the message cap");
    let cookie = rig.signed_in().await;

    let (status, headers, body) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "text/html; charset=utf-8");
    assert_eq!(headers.get("x-dsh-page").unwrap(), "1", "DSH's own headers pass");
    assert!(headers.get(header::SET_COOKIE).is_none(), "set-cookie is dropped");
    for hub_header in ["x-content-type-options", "content-security-policy", "referrer-policy", "x-frame-options"] {
        assert!(headers.get(hub_header).is_none(), "{hub_header} is the Hub's and must not be added to a relayed answer");
    }
    let body = String::from_utf8(body.to_vec()).expect("the page is text");
    assert!(body.contains("<title>DSH</title>") && body.contains("official page"), "{body}");

    // The chunks of a streamed body reach the browser as the body.
    let (status, headers, body) = rig.page("GET", "/chunks", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "text/plain");
    assert_eq!(body, "first<second>third");

    // Nothing under /m/<id>/ is the Hub's own (the final plan of 2026-12-03): the path
    // /healthz reaches the machine like any page path, and the Hub answers nothing itself.
    let (status, _, _) = rig.page("GET", "/healthz", Some(&cookie), &[], Vec::new()).await;
    assert_ne!(status, StatusCode::OK, "the fake DSH has no /healthz");

    gate.until(|log| log.ended.lock().unwrap().len() >= 2).await;
    let opens = gate.log.opens.lock().unwrap().clone();
    assert_eq!(opens.iter().map(|(_, request)| request.path.as_str()).collect::<Vec<_>>(), ["/", "/chunks", "/healthz"]);
    assert!(opens.iter().all(|(_, request)| request.method == "GET"));
    let first = opens[0].1.headers.clone();
    assert!(first.iter().any(|(name, _)| name == "host"), "the Host reaches the gate (the gate rewrites it)");
    assert!(!first.iter().any(|(name, _)| name == "cookie"), "the browser's cookie never reaches the machine");
    rig.cleanup().await;
}

#[tokio::test]
async fn a_request_body_reaches_the_gate_under_the_stream_credit() {
    let Some(rig) = rig("tunnel-body", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    // More than the stream's credit: the Hub may only send what the gate grants back.
    let body: Vec<u8> = (0..3 * DEFAULT_INITIAL_CREDIT as usize).map(|i| (i % 251) as u8).collect();
    // The browser's Origin of the relayed page is the Hub's public origin.
    let (status, headers, echoed) = rig.page("POST", "/echo?x=1&y=2", Some(&cookie), &[("origin", ORIGIN.to_owned())], body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(echoed.as_ref(), body.as_slice(), "the whole body reached the machine and came back");
    assert_eq!(headers.get("x-saw-method").unwrap(), "POST");
    assert_eq!(headers.get("x-saw-path").unwrap(), "/echo");
    assert_eq!(headers.get("x-saw-query").unwrap(), "x=1&y=2");
    assert_eq!(headers.get("x-saw-cookie").unwrap(), "none", "the browser's Hub cookie is not DSH's");
    assert_eq!(headers.get("x-saw-origin").unwrap(), ORIGIN, "the other headers pass");
    assert!(headers.get(header::SET_COOKIE).is_none());
    gate.until(|log| log.ended.lock().unwrap().len() >= 1).await;
    rig.cleanup().await;
}

/// The `Max-Age` of a `Set-Cookie` header, in seconds.
fn max_age_of(set_cookie: &str) -> u64 {
    let attribute = set_cookie_attributes(set_cookie).into_iter().find(|attribute| attribute.starts_with("max-age=")).unwrap_or_else(|| panic!("a Max-Age: {set_cookie}"));
    attribute["max-age=".len()..].parse().expect("Max-Age in seconds")
}

/// Q3 of the 2026-12-04 flow review: a machine cookie lasts at most 12 hours even under a
/// 30-day Hub session, the Hub checking the end itself (a browser that keeps the cookie gets
/// 401); the Hub session lives on and enters again. Under a 12-hour session that proves once
/// only, the cookie keeps the session's end. A 12-hour session whose device is trusted is
/// carried past the cap (2026-12-16: the trust's end and twelve hours), and its cookie follows
/// the trust instead of the cap (Q1 of 2026-12-16): the next test holds that end to the day.
#[tokio::test]
async fn a_machine_cookie_lasts_at_most_twelve_hours_whatever_the_hub_session() {
    const HOURS_12_MS: u64 = 12 * 3600 * 1000;
    let Some(rig) = rig("tunnel-cookie-cap", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    rig.grant().await;
    // "Keep me signed in": a 30-day Hub session.
    rig.now.fetch_add(totp::STEP_MS, Ordering::SeqCst);
    let code = totp::code(&rig.secret.lock().unwrap(), rig.now.load(Ordering::SeqCst)).expect("the secret is base32");
    let (status, body, kept) = rig.login_cookie(json!({ "account": rig.name, "password": PASSWORD, "totp": code, "keepSignedIn": true })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let kept = kept.expect("the session cookie");
    // The sign-in's own proof opens the first machine (2026-12-15): no trust, so the cap rules.
    let (status, headers, body) = rig.enter_navigate(Some(&kept)).await;
    let location = handed_over(status, &headers, &body);
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "the redemption redirects to the page root: {}", String::from_utf8_lossy(&body));
    let set_cookie = headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie").to_owned();
    assert_eq!(max_age_of(&set_cookie), 12 * 3600, "the cap, not the session's 30 days: {set_cookie}");
    let cookie = set_cookie_value(&set_cookie);

    rig.now.fetch_add(HOURS_12_MS - 1000, Ordering::SeqCst);
    let (status, _, _) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "a second before the cap");
    rig.now.fetch_add(1000, Ordering::SeqCst);
    let (status, _, body) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!((status, error_of(&body).as_str()), (StatusCode::UNAUTHORIZED, "unauthenticated"), "the Hub ends the cookie itself");
    let (status, _, _) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "and forgets it");
    let (status, whoami) = rig.hub_get("/api/v0/whoami", &kept).await;
    assert_eq!(status, StatusCode::OK, "the Hub session lives on: {whoami}");
    // Entering again with a single-use proof: no trust here either, and the cap rules again.
    let (status, _) = rig.prove(&kept, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, headers, body) = rig.enter_navigate(Some(&kept)).await;
    let location = handed_over(status, &headers, &body);
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "the redemption redirects to the page root: {}", String::from_utf8_lossy(&body));
    let set_cookie = headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie").to_owned();
    assert_eq!(max_age_of(&set_cookie), 12 * 3600, "the cap again: {set_cookie}");
    let again = set_cookie_value(&set_cookie);
    let (status, _, _) = rig.page("GET", "/", Some(&again), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "entering again gives a new cookie");

    // A 12-hour session that proves once only: the cookie ends with it, a little before the cap.
    let regular = rig.cookie().await;
    let (status, _) = rig.prove(&regular, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, headers, body) = rig.enter_navigate(Some(&regular)).await;
    let location = handed_over(status, &headers, &body);
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "the redemption redirects to the page root: {}", String::from_utf8_lossy(&body));
    let set_cookie = headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie").to_owned();
    let max_age = max_age_of(&set_cookie);
    assert!(max_age < 12 * 3600 && max_age > 12 * 3600 - 300, "the session's remaining life: {set_cookie}");
    // The same session, its device trusted: the trust carries it past the cap, and the cookie
    // follows the trust - seven days from now - not the cap (Q1 of 2026-12-16).
    let (status, _) = rig.prove(&regular, Some(true)).await;
    assert_eq!(status, StatusCode::OK);
    let set_cookie = rig.machine_set_cookie(&regular).await;
    assert_eq!(max_age_of(&set_cookie), 7 * 24 * 3600, "a trusted device's cookie lives as long as the trust: {set_cookie}");
    rig.cleanup().await;
}

/// Q7 of the 2026-12-04 flow review: a relayed request that can change state and names another
/// origin is refused with 403 `origin_not_allowed` and never reaches the machine; a GET from
/// anywhere, a POST without an Origin and a WebSocket from the Hub's own origin pass.
#[tokio::test]
async fn a_foreign_origin_cannot_write_through_the_relay() {
    let Some(rig) = rig("tunnel-origin", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let foreign = || vec![("origin", "https://attacker.example".to_owned())];

    let (status, _, body) = rig.page("POST", "/echo", Some(&cookie), &foreign(), b"x".to_vec()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error_of(&body), "origin_not_allowed");
    let (status, _, body) = rig.page("DELETE", "/echo", Some(&cookie), &foreign(), Vec::new()).await;
    assert_eq!((status, error_of(&body).as_str()), (StatusCode::FORBIDDEN, "origin_not_allowed"));
    // The Hub's own lookalike: scheme, host and port must all match.
    let (status, _, body) = rig.page("POST", "/echo", Some(&cookie), &[("origin", "https://127.0.0.1:50590".to_owned())], b"x".to_vec()).await;
    assert_eq!((status, error_of(&body).as_str()), (StatusCode::FORBIDDEN, "origin_not_allowed"));
    // Without the machine cookie the Origin is still checked first: the refusal names the Origin.
    let (status, _, body) = rig.page("POST", "/echo", None, &foreign(), b"x".to_vec()).await;
    assert_eq!((status, error_of(&body).as_str()), (StatusCode::FORBIDDEN, "origin_not_allowed"));
    let mut upgrade = vec![("host", rig.host()), ("cookie", format!("{MACHINE_COOKIE_NAME}={cookie}"))];
    upgrade.extend(foreign());
    assert_eq!(connect(rig.addr, &rig.page_path("/ws"), &upgrade).await.unwrap_err(), 403, "a cross-site WebSocket");
    assert!(gate.log.opens.lock().unwrap().is_empty(), "nothing refused reached the machine");

    let (status, _, _) = rig.page("GET", "/", Some(&cookie), &foreign(), Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "a GET is not checked: it changes nothing, and CORS keeps its answer from the other site");
    let (status, _, echoed) = rig.page("POST", "/echo", Some(&cookie), &[], b"no origin".to_vec()).await;
    assert_eq!((status, echoed.as_ref()), (StatusCode::OK, b"no origin".as_slice()), "no Origin header, as a non-browser client sends");
    let (mut ws, status, _) = browser_ws_answer(&rig, "/ws", &cookie, &[("origin", ORIGIN.to_owned())]).await;
    assert_eq!(status, 101, "the page's own WebSocket");
    ws.send(WsMessage::text("same origin")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("same origin"));
    let paths: Vec<String> = gate.log.opens.lock().unwrap().iter().map(|(_, request)| format!("{} {}", request.method, request.path)).collect();
    assert_eq!(paths, ["GET /", "POST /echo", "GET /ws"]);
    rig.cleanup().await;
}

#[tokio::test]
async fn a_websocket_of_the_page_echoes_in_both_directions() {
    let Some(rig) = rig("tunnel-ws", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    // This browser offers no extension, so the socket stays plain RFC 6455. The Hub's own
    // permessage-deflate negotiation (the record of 2026-12-07) has its own tests below; DSH's
    // extensions never pass either way, as the gate dials DSH without negotiation.
    let (mut ws, status, answer) = browser_ws_answer(&rig, "/ws", &cookie, &[]).await;
    assert_eq!(status, 101, "the Hub completes the upgrade DSH answered");
    let token = |name: &str| answer.get(name).and_then(|value| value.to_str().ok()).map(|value| value.to_ascii_lowercase());
    assert_eq!(token("upgrade").as_deref(), Some("websocket"));
    assert_eq!(token("connection").as_deref(), Some("upgrade"));
    assert!(answer.contains_key("sec-websocket-accept"), "the accept of the browser's key");
    assert!(!answer.contains_key("sec-websocket-extensions"), "no extension is agreed: {answer:?}");
    assert!(!answer.contains_key(header::SET_COOKIE), "set-cookie never passes: {answer:?}");
    ws.send(WsMessage::text("ping from the browser")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("ping from the browser"));
    ws.send(WsMessage::binary(vec![1, 2, 3, 0])).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::binary(vec![1, 2, 3, 0]), "binary stays binary");
    ws.send(WsMessage::text("second")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("second"));
    // The browser closes: the gate learns it and closes the DSH side.
    ws.send(WsMessage::Close(None)).await.expect("sent");
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.code == CloseCode::Aborted && reason.message.contains("browser-closed"))).await;
    let opens = gate.log.opens.lock().unwrap().clone();
    let open = opens.iter().find(|(_, request)| request.path == "/ws").expect("the open reached the gate");
    assert!(open.1.headers.iter().any(|(name, value)| name == "upgrade" && value == "websocket"), "the upgrade is a header pair");
    assert!(open.1.headers.iter().any(|(name, _)| name == "sec-websocket-key"), "the browser's handshake headers pass");
    assert!(!open.1.headers.iter().any(|(name, _)| name == "cookie"));
    rig.cleanup().await;
}

/// The tunnel of the piece tests (the contract of 2026-12-07): a data frame is `PIECE_DATA`
/// bytes, so a message of 20,000 bytes needs five frames while the test stays light; the message
/// cap is the contract's default.
fn piece_tunnel() -> TunnelConfig {
    TunnelConfig { max_data_bytes: PIECE_DATA as u32, ..TunnelConfig::default() }
}

/// The contract of 2026-12-07: `tunnel-ready` announces `maxMessageBytes` (the negotiation), the
/// gate sends a WebSocket message of DSH that does not fit one data frame as `data-more` pieces
/// (type byte 0x09) closed by a text `data` frame (0x83), and the browser side receives exactly
/// ONE text message equal to their concatenation; the stream is in step afterwards, and the Hub
/// itself sends no piece.
#[tokio::test]
async fn a_websocket_message_arrives_in_data_more_pieces_as_one_browser_message() {
    let Some(rig) = rig("tunnel-pieces", piece_tunnel()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    assert_eq!(gate.ready.max_message_bytes(), Some(DEFAULT_MAX_MESSAGE_BYTES), "{:?}", gate.ready);
    let cookie = rig.signed_in().await;
    let (mut ws, status) = browser_ws(&rig, "/ws-big", &cookie).await;
    assert_eq!(status, 101);
    let greeting = ascii_greeting();
    assert_eq!(greeting.len(), GREETING_LEN);
    // What the gate sends is on the wire as the contract spells it: a piece is 0x09, and the
    // last piece is an ordinary data frame with the text bit.
    let id = StreamId::new(1).unwrap();
    let piece = page_tunnel::encode(&Frame::DataMore { stream: id, payload: Bytes::from(vec![0; 8]) });
    let last = page_tunnel::encode(&Frame::Data { stream: id, text: true, payload: Bytes::from(vec![0; 8]) });
    assert_eq!((FrameType::DataMore.as_str(), piece[0], last[0]), ("data-more", 0x09, 0x83));
    // The fake DSH greets with the text and then the same bytes as a binary: four pieces of
    // PIECE_DATA and a last data frame each, 20,000 bytes per message.
    gate.until(|log| log.pieces.lock().unwrap().len() >= 8).await;
    let pieces = gate.pieces();
    assert_eq!(pieces, vec![(pieces[0].0, PIECE_DATA); 8], "{pieces:?}");
    // One text message, exactly the greeting: the pieces were joined, none delivered alone; and
    // the binary greeting arrives as one binary message by its final frame's bit.
    assert_eq!(next_message(&mut ws).await, WsMessage::text(greeting), "one text message, the concatenation of the pieces and the last frame");
    assert_eq!(next_message(&mut ws).await, WsMessage::binary(ascii_greeting().into_bytes()), "one binary message, the same pieces closed by a data frame without the text bit");
    // The next message is the echo of the browser's own: no leftover piece became a message.
    ws.send(WsMessage::text("after")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("after"), "the stream is in step after the pieces");
    assert!(gate.log.hub_pieces.lock().unwrap().is_empty(), "the Hub never sends a piece");
    // The browser closes: the gate learns it, as on any stream.
    ws.send(WsMessage::Close(None)).await.expect("sent");
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.message.contains("browser-closed"))).await;
    rig.cleanup().await;
}

/// The contract of 2026-12-07: a multi-byte character cut by a piece boundary. The Hub judges
/// the UTF-8 of the WHOLE message, so a text message whose first piece ends inside an `é`
/// arrives as text, whole; the same bytes whose final `data` frame has no text bit arrive as one
/// binary message.
#[tokio::test]
async fn a_multi_byte_character_cut_by_a_piece_boundary_arrives_whole_as_text() {
    let Some(rig) = rig("tunnel-pieces-utf8", piece_tunnel()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut ws, status) = browser_ws(&rig, "/ws-utf8", &cookie).await;
    assert_eq!(status, 101);
    let greeting = utf8_greeting();
    let bytes = greeting.as_bytes();
    assert_eq!(bytes.len(), GREETING_LEN);
    // The first piece ends inside an é: a receiver judging a piece alone would fail it.
    assert!(std::str::from_utf8(&bytes[..PIECE_DATA]).is_err(), "the first piece cuts a character in two");
    assert!(std::str::from_utf8(&bytes[PIECE_DATA..]).is_err(), "and the rest alone starts mid-character");
    assert!(std::str::from_utf8(bytes).is_ok(), "the whole is text");
    assert_eq!(next_message(&mut ws).await, WsMessage::text(greeting.clone()), "text, judged whole");
    assert_eq!(next_message(&mut ws).await, WsMessage::binary(bytes.to_vec()), "binary by the final frame's text bit");
    // Eight pieces in all, four per message, all of one stream and each PIECE_DATA bytes.
    let pieces = gate.pieces();
    assert_eq!(pieces.len(), 8, "{pieces:?}");
    assert!(pieces.iter().all(|(stream, size)| *stream == pieces[0].0 && *size == PIECE_DATA), "{pieces:?}");
    ws.send(WsMessage::text("after")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("after"), "the stream is in step after the pieces");
    rig.cleanup().await;
}

/// The contract of 2026-12-07: the Hub does not trust the gate's cap. A gate that sends the
/// pieces of a message past `maxMessageBytes` (which a gate of the contract never does) sees the
/// Hub close the stream with `limit`, and the browser gets the close and nothing of the message:
/// once when a piece passes the cap, once when only the final `data` frame does. The tunnel
/// itself stays open.
#[tokio::test]
async fn a_websocket_message_over_max_message_bytes_closes_the_stream_with_limit() {
    // 20,000 bytes in pieces of 4096: four, then the 3664-byte data frame. A cap of 8192 is
    // passed by the third piece; a cap of 16384 by the final frame alone. (A cap under the
    // tunnel's own message size would refuse the hello before any stream.)
    for (tag, cap, passed_by) in [("tunnel-pieces-cap-piece", 8192, "a piece"), ("tunnel-pieces-cap-last", 16384, "the final data frame")] {
        let config = TunnelConfig { max_data_bytes: PIECE_DATA as u32, max_message_bytes: cap, ..TunnelConfig::default() };
        let Some(rig) = rig(tag, config).await else { return };
        let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
        assert_eq!(gate.ready.max_message_bytes(), Some(cap), "{:?}", gate.ready);
        gate.send_past_cap();
        let cookie = rig.signed_in().await;
        let (mut ws, status) = browser_ws(&rig, "/ws-big", &cookie).await;
        assert_eq!(status, 101);
        // The browser gets the close, and nothing of the message before it.
        let (code, reason) = match tokio::time::timeout(WAIT, ws.next()).await.expect("the Hub closes within the wait") {
            Some(Ok(WsMessage::Close(Some(frame)))) => (u16::from(frame.code), frame.reason.to_string()),
            other => panic!("nothing of the message, only the close ({passed_by} passes the cap): {other:?}"),
        };
        assert_eq!((code, reason.as_str()), (1009, CLOSE_MESSAGE_OVER_LIMIT), "{passed_by} passes the cap");
        // The gate is told with the same reason, and the pieces did go over the wire.
        gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.code == CloseCode::Limit && reason.message == CLOSE_MESSAGE_OVER_LIMIT)).await;
        assert!(gate.pieces().len() >= 3, "the gate sent the pieces up to the cap: {:?}", gate.pieces());
        // The tunnel lives on: the next stream works.
        let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
        assert_eq!(status, 101);
        ws.send(WsMessage::text("still")).await.expect("sent");
        assert_eq!(next_message(&mut ws).await, WsMessage::text("still"), "the tunnel stays open after a limit");
        rig.cleanup().await;
    }
}

/// The contract of 2026-12-07: on an HTTP stream a `data-more` means the same as a `data` frame
/// (a body has no message boundary). The gates never send one; told to, the fake gate sends each
/// chunk of the body as a piece and its last piece, and the browser's body is the whole answer
/// with the stream closed as every completed answer is, not with `limit`.
#[tokio::test]
async fn an_http_stream_receiving_data_more_pieces_delivers_the_bytes_as_the_body() {
    let Some(rig) = rig("tunnel-pieces-http", piece_tunnel()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    gate.send_http_body_in_pieces();
    let cookie = rig.signed_in().await;
    let (status, headers, body) = rig.page("GET", "/chunks", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "text/plain");
    assert_eq!(body, "first<second>third", "the pieces and their last pieces are the body, in order");
    // Three pieces went over the wire on one stream: fir|st<, seco|nd>, thi|rd.
    let pieces = gate.pieces();
    let stream = pieces[0].0;
    assert_eq!(pieces, vec![(stream, 3), (stream, 4), (stream, 3)], "{pieces:?}");
    assert!(gate.log.hub_pieces.lock().unwrap().is_empty(), "the Hub never sends a piece");
    // The answer ended with `end`, and the stream was closed as every completed answer is.
    gate.until(|log| log.ended.lock().unwrap().contains(&stream)).await;
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(id, _)| *id == stream)).await;
    let closes: Vec<_> = gate.closes().into_iter().filter(|(id, _, _)| *id == stream).collect();
    assert!(closes.iter().all(|(_, code, _)| *code == CloseCode::Aborted), "no limit: {closes:?}");
    rig.cleanup().await;
}

#[tokio::test]
async fn no_session_is_401_and_no_grant_is_403_even_with_the_machine_online() {
    let Some(rig) = rig("tunnel-refusals", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    // The sign-in's own proof of one Open lapses first (its test is
    // a_sign_in_with_a_code_opens_one_machine_without_a_second_code).
    rig.now.fetch_add(SIGN_IN_WINDOW_MS, Ordering::SeqCst);
    // The enter route on the Hub's own Host: the relay's refusals, as JSON.
    let (status, _, body) = rig.enter(None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "no session");
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "no fresh proof: before the grant (2026-12-03)");
    rig.proved(&hub_cookie).await;
    let (status, headers, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "forbidden".to_owned()), "no grant");
    assert!(headers.get(header::LOCATION).is_none(), "no ticket without a grant");
    // A machine's page reads its own cookie only: nothing, junk, or the Hub's cookie is 401.
    // The Hub's cookie reaches the Hub under /m/ too (the same host), but the relay never
    // reads it, and a client that sends it instead is a stranger: that is why the ticket exists.
    assert_eq!(rig.refusal("/", None).await, (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()));
    assert_eq!(rig.refusal("/", Some("not-a-session")).await, (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()));
    let (status, _, body) = rig.page_as("GET", "/", Some(&format!("{}={hub_cookie}", sessions::COOKIE_NAME)), &[], Vec::new()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "the Hub's cookie alone is nobody on a machine's page");
    let (status, _, body) = rig.page("GET", "/echo", Some(&hub_cookie), &[], Vec::new()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "and not under the machine cookie's name either");
    // With a grant the hand-off works and the same request passes.
    rig.grant().await;
    let cookie = rig.machine_cookie(&hub_cookie).await;
    let (status, _, body) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    rig.cleanup().await;
}

#[tokio::test]
async fn an_offline_machine_is_503_and_comes_online_with_its_tunnel() {
    let Some(rig) = rig("tunnel-offline", TunnelConfig::default()).await else { return };
    let hub_cookie = rig.cookie().await;
    rig.proved(&hub_cookie).await;
    rig.grant().await;
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::SERVICE_UNAVAILABLE, "machine_offline".to_owned()), "no ticket for an offline machine");
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.machine_cookie(&hub_cookie).await;
    let (status, _, body) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "the page comes through the tunnel: {}", String::from_utf8_lossy(&body));
    assert!(String::from_utf8_lossy(&body).contains("official page"));
    rig.cleanup().await;
}

#[tokio::test]
async fn a_revoked_grant_closes_the_live_streams_with_revoked_and_the_next_request_is_access_revoked() {
    let Some(rig) = rig("tunnel-revoke", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    ws.send(WsMessage::text("live")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("live"));
    let (status, _, mut endless) = rig.page_stream("/never-ends", &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(endless.next().await.expect("a first chunk").expect("a chunk").len() > 0);

    // The Hub command line's revoke: the table row, the NOTIFY, the listener.
    let account_id = rig.account_id().await;
    let revoked = machine_grants::revoke(&rig.admin, &rig.machine, account_id, Some("test")).await.expect("revoke").expect("a live row");
    assert!(revoked.revoked_at_ms.is_some());

    let (code, reason) = browser_close(&mut ws).await;
    assert_eq!(code, 1008, "revoked closes the browser's WebSocket with policy");
    assert!(reason.contains("revoked"), "{reason}");
    match tokio::time::timeout(WAIT, endless.next()).await.expect("the endless body ends within the wait") {
        Some(Err(_)) => {}
        other => panic!("a closed stream is a truncated body, never a clean end: {other:?}"),
    }
    gate.until(|log| log.closes.lock().unwrap().iter().filter(|(_, reason)| reason.code == CloseCode::Revoked).count() >= 2).await;
    // Mutual revocation (the evening decision of 2026-12-03): the machine's gate is told, and
    // the account's next request names the reason.
    gate.until(|log| log.texts.lock().unwrap().iter().any(|text| text.contains(r#""t":"access-revoked""#))).await;
    let told = gate.log.texts.lock().unwrap().clone();
    let frame: Value = serde_json::from_str(told.last().expect("a text frame")).expect("JSON");
    assert_eq!((frame["t"].as_str(), frame["account"].as_str()), (Some("access-revoked"), Some(account_id.to_string().as_str())));
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::FORBIDDEN, "access_revoked".to_owned()));
    // A fresh grant readmits: the newest row of the pair decides.
    rig.grant().await;
    let (status, _, _) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK);
    rig.cleanup().await;
}

/// The deployment review of 2026-12-05: a relayed WebSocket or streamed answer lives no longer
/// than the access that admitted it. The Hub's sweep (`expire_streams`, every 5 s in the binary,
/// called here at chosen clock times) reads the grant again at its end: renewed, the streams go
/// on; ended, they close with `revoked` and the next request answers `grant_expired`.
#[tokio::test]
async fn a_live_stream_ends_when_its_access_expires_unless_the_access_was_renewed() {
    const MINUTES_10_MS: i64 = 600_000;
    let Some(rig) = rig("tunnel-access-end", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    let account_id = rig.account_id().await;
    let ends = rig.hub.now_ms() as i64 + MINUTES_10_MS;
    machine_grants::grant(&rig.admin, &rig.machine, account_id, Some("test"), Some(ends)).await.expect("grant");
    let cookie = rig.machine_cookie(&hub_cookie).await;
    let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    ws.send(WsMessage::text("live")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("live"));
    let (status, _, mut endless) = rig.page_stream("/never-ends", &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(endless.next().await.expect("a first chunk").expect("a chunk").len() > 0);
    let pool = rig.hub.store().pool();

    // Renewed before its end: the streams' end moves with the access.
    machine_grants::renew(&rig.admin, &rig.machine, account_id, Some(ends + MINUTES_10_MS), Some("test")).await.expect("renew").expect("a live row");
    rig.now.store(ends as u64, Ordering::SeqCst);
    assert_eq!(rig.hub.tunnels().expire_streams(pool, rig.hub.now_ms()).await, 0, "a renewed access keeps its streams");
    ws.send(WsMessage::text("still")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("still"));

    // The renewed end, renewed no further: both streams close with `revoked`.
    rig.now.store((ends + MINUTES_10_MS) as u64, Ordering::SeqCst);
    assert_eq!(rig.hub.tunnels().expire_streams(pool, rig.hub.now_ms()).await, 2);
    let (code, reason) = browser_close(&mut ws).await;
    assert_eq!(code, 1008, "an ended access closes the browser's WebSocket with policy");
    assert!(reason.contains("expired"), "{reason}");
    match tokio::time::timeout(WAIT, endless.next()).await.expect("the endless body ends within the wait") {
        Some(Err(_)) => {}
        other => panic!("a closed stream is a truncated body, never a clean end: {other:?}"),
    }
    gate.until(|log| log.closes.lock().unwrap().iter().filter(|(_, reason)| reason.code == CloseCode::Revoked).count() >= 2).await;
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::FORBIDDEN, "grant_expired".to_owned()));
    rig.cleanup().await;
}

/// The same review: a live stream ends with the machine cookie that opened it (the Hub session's
/// end, or the cookie's cap), even when the access lives on.
#[tokio::test]
async fn a_live_stream_ends_with_the_machine_cookie_that_opened_it() {
    let Some(rig) = rig("tunnel-sign-in-end", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let ends = rig.hub.tunnels().machine_session(&cookie).expect("the Hub keeps the machine cookie").expires_at_ms;
    let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    ws.send(WsMessage::text("live")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("live"));
    let pool = rig.hub.store().pool();

    rig.now.store(ends - 1, Ordering::SeqCst);
    assert_eq!(rig.hub.tunnels().expire_streams(pool, rig.hub.now_ms()).await, 0, "a millisecond before the cookie's end");
    ws.send(WsMessage::text("still")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("still"));
    rig.now.store(ends, Ordering::SeqCst);
    assert_eq!(rig.hub.tunnels().expire_streams(pool, rig.hub.now_ms()).await, 1);
    let (code, reason) = browser_close(&mut ws).await;
    assert_eq!(code, 1008, "an ended sign-in closes the browser's WebSocket with policy");
    assert!(reason.contains("sign-in ended"), "{reason}");
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.code == CloseCode::Revoked)).await;
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()));
    rig.cleanup().await;
}

#[tokio::test]
async fn over_max_streams_the_gate_is_told_limit_and_the_browser_gets_machine_busy() {
    let Some(rig) = rig("tunnel-limit", TunnelConfig { max_streams: 2, ..TunnelConfig::default() }).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (first, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    let (_second, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::SERVICE_UNAVAILABLE, "machine_busy".to_owned()));
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.code == CloseCode::Limit)).await;
    let (reserved, _, message) = gate.closes().into_iter().find(|(_, code, _)| *code == CloseCode::Limit).expect("the limit close");
    assert!(message.contains("maxStreams"), "{message}");
    // The reserved id got its open (the contract's answer to a limit), then the close.
    assert!(gate.log.opens.lock().unwrap().iter().any(|(stream, _)| *stream == reserved), "the reserved stream was opened first");
    // The two live streams keep echoing.
    let mut first = first;
    first.send(WsMessage::text("still open")).await.expect("sent");
    assert_eq!(next_message(&mut first).await, WsMessage::text("still open"));
    rig.cleanup().await;
}

#[tokio::test]
async fn a_second_tunnel_for_a_machine_replaces_the_first_and_a_silent_gate_is_closed() {
    let Some(rig) = rig("tunnel-replace", TunnelConfig { heartbeat: Duration::from_millis(150), ..TunnelConfig::default() }).await else { return };
    let mut first = connect_gate(&rig, &[]).await.expect("the first tunnel opens");
    let _second = connect_gate(&rig, &[]).await.expect("the second tunnel opens");
    let (code, reason) = first.closed().await;
    assert_eq!((code, reason.as_str()), (1008, CLOSE_REPLACED));
    // The second gate keeps its socket open but stops answering pings: the Hub closes it
    // within two heartbeats and the machine is offline again.
    let mut second = connect_gate(&rig, &[]).await.expect("the third tunnel opens");
    second.go_silent();
    let (code, reason) = second.closed().await;
    assert_eq!(code, 1008);
    assert!(reason.contains("heartbeat"), "{reason}");
    let deadline = tokio::time::Instant::now() + WAIT;
    while rig.hub.tunnels().machine(&rig.machine).is_some_and(|machine| machine.online) {
        assert!(tokio::time::Instant::now() < deadline, "the Hub closed the silent tunnel within the wait");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let hub_cookie = rig.cookie().await;
    rig.proved(&hub_cookie).await;
    rig.grant().await;
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::SERVICE_UNAVAILABLE, "machine_offline".to_owned()), "the machine is offline again");
    rig.cleanup().await;
}

#[tokio::test]
async fn only_a_gate_s_hello_opens_the_tunnel() {
    let Some(rig) = rig("tunnel-hello", TunnelConfig::default()).await else { return };
    // A browser (an Origin) is refused at the upgrade; the Hub reads no cookie here.
    assert_eq!(connect(rig.addr, "/tunnel", &[("origin", "http://127.0.0.1:50590".to_owned())]).await.unwrap_err(), 403);
    // Not the host role, or without the tunnel capability: the standard error, then 1008.
    for (hello, why) in [
        (json!({ "t": "hello", "role": "ctrl", "deviceId": rig.machine, "name": "x", "room": HELLO_ROOM, "caps": [page_tunnel::CAPABILITY] }), "role host"),
        (json!({ "t": "hello", "role": "host", "deviceId": rig.machine, "name": "x", "room": HELLO_ROOM, "caps": ["drc.noise.v1"] }), "caps drc.pagetunnel.v0"),
    ] {
        let (ws, _, _) = connect(rig.addr, "/tunnel", &[]).await.expect("the upgrade opens");
        let (mut sink, mut stream) = ws.split();
        sink.send(WsMessage::text(hello.to_string())).await.expect("sent");
        let answer = text_frame(&mut stream, "error").await;
        assert_eq!(answer["code"], "unauthorized", "{answer}");
        let (code, reason) = browser_close(&mut stream).await;
        assert_eq!(code, 1008);
        assert!(reason.contains(why), "{reason}");
    }
    // A machine id that is not the hello's device is refused before the registry sees it.
    let (ws, _, _) = connect(rig.addr, "/tunnel", &[]).await.expect("the upgrade opens");
    let (mut sink, mut stream) = ws.split();
    let hello = json!({ "t": "hello", "role": "host", "deviceId": rig.machine, "name": rig.machine, "room": HELLO_ROOM, "caps": [page_tunnel::CAPABILITY] });
    sink.send(WsMessage::text(hello.to_string())).await.expect("sent");
    text_frame(&mut stream, "welcome").await;
    sink.send(WsMessage::text(serde_json::to_string(&ConnectionMessage::machine("another-machine", "x", json!(null))).expect("serializes"))).await.expect("sent");
    let answer = text_frame(&mut stream, "error").await;
    assert_eq!(answer["code"], "unauthorized", "{answer}");
    let (code, reason) = browser_close(&mut stream).await;
    assert_eq!(code, 1008);
    assert!(reason.contains("deviceId"), "{reason}");
    assert!(!rig.hub.tunnels().machine(&rig.machine).is_some_and(|machine| machine.online), "a refused announcement registers nothing");
    rig.cleanup().await;
}

/// Q8 of the 2026-12-04 flow review: a page navigation the Hub refuses on its own behalf is 303
/// to the machine list with the machine and the reason, on the relay, the redemption and the
/// enter route; the page's own requests (fetch metadata other than `navigate`, no HTML in
/// `Accept`, a WebSocket) keep the JSON, and DSH's own answers to a navigation pass as they are.
#[tokio::test]
async fn a_refused_page_navigation_lands_on_the_machine_list_with_its_reason() {
    let Some(rig) = rig("tunnel-navigation", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let navigate = || vec![("sec-fetch-mode", "navigate".to_owned()), ("accept", "text/html,application/xhtml+xml".to_owned())];
    let to_list = |reason: &str| format!("/machines?machine={}&reason={reason}", rig.machine);
    let location_of = |headers: &HeaderMap| headers.get(header::LOCATION).expect("a location").to_str().expect("a location").to_owned();

    // No machine cookie: the reload of an open page after a Hub restart.
    let (status, headers, body) = rig.page("GET", "/", None, &navigate(), Vec::new()).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{}", String::from_utf8_lossy(&body));
    assert_eq!(location_of(&headers), to_list("unauthenticated"));
    assert_eq!(headers.get(header::CACHE_CONTROL).expect("no-store"), "no-store");
    assert!(body.is_empty(), "a redirect, no JSON");
    // A browser that sends no fetch metadata: a GET that accepts HTML.
    let (status, headers, _) = rig.page("GET", "/sessions", None, &[("accept", "text/html".to_owned())], Vec::new()).await;
    assert_eq!((status, location_of(&headers)), (StatusCode::SEE_OTHER, to_list("unauthenticated")));
    // The page's own requests keep the contract's JSON.
    for extra in [vec![("sec-fetch-mode", "cors".to_owned()), ("accept", "text/html".to_owned())], vec![("accept", "application/json".to_owned())], Vec::new()] {
        let (status, _, body) = rig.page("GET", "/", None, &extra, Vec::new()).await;
        assert_eq!((status, error_of(&body).as_str()), (StatusCode::UNAUTHORIZED, "unauthenticated"), "{extra:?}");
    }
    let (status, _, body) = rig.page("POST", "/echo", None, &[("accept", "text/html".to_owned())], b"x".to_vec()).await;
    assert_eq!((status, error_of(&body).as_str()), (StatusCode::UNAUTHORIZED, "unauthenticated"), "a POST without fetch metadata is not taken for a navigation");
    assert_eq!(connect(rig.addr, &rig.page_path("/ws"), &[("host", rig.host()), ("accept", "text/html".to_owned())]).await.unwrap_err(), 401, "a WebSocket is never a navigation");

    // With an access: DSH's own answers to a navigation pass, its 404 included.
    let hub_cookie = rig.cookie().await;
    rig.grant().await;
    let cookie = rig.machine_cookie(&hub_cookie).await;
    let (status, _, _) = rig.page("GET", "/", Some(&cookie), &navigate(), Vec::new()).await;
    assert_eq!(status, StatusCode::OK);
    let (status, headers, _) = rig.page("GET", "/no-such-page", Some(&cookie), &navigate(), Vec::new()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "DSH's own 404 is not the Hub's refusal");
    assert!(headers.get(header::LOCATION).is_none());
    // The phone that changed networks reloads the page.
    let (status, headers, _) = rig.page_from(PEER2, "GET", "/", Some(&format!("{MACHINE_COOKIE_NAME}={cookie}")), &navigate(), Vec::new()).await;
    assert_eq!((status, location_of(&headers)), (StatusCode::SEE_OTHER, to_list("ip_changed")));

    // The redemption: a spent ticket followed again.
    let location = enter_location(&rig, &hub_cookie).await;
    let (status, _, _) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "the first redemption sets the cookie");
    let query = location.split_once('?').expect("the ticket query").1.to_owned();
    let (status, headers, _) = rig.page("GET", &format!("/?{query}"), None, &navigate(), Vec::new()).await;
    assert_eq!((status, location_of(&headers)), (StatusCode::SEE_OTHER, to_list("bad_ticket")));

    // The enter route, once the device's trust ran out (the session outlives it by twelve
    // hours, 2026-12-16): the web client's fetch keeps the JSON, a navigation (a bookmarked
    // enter link) lands on the list.
    rig.now.fetch_add(TRUSTED_WINDOW_MS + 1000, Ordering::SeqCst);
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body).as_str()), (StatusCode::FORBIDDEN, "proof_required"));
    let mut request = Request::builder()
        .uri(format!("/api/v0/machines/{}/enter", rig.machine))
        .header(header::HOST, rig.host())
        .header(header::COOKIE, format!("{}={hub_cookie}", sessions::COOKIE_NAME))
        .header("sec-fetch-mode", "navigate")
        .body(Body::empty())
        .expect("a plain request");
    request.extensions_mut().insert(axum::extract::ConnectInfo(PEER));
    let response = rig.app.clone().oneshot(request).await.expect("the router answers");
    assert_eq!((response.status(), location_of(response.headers())), (StatusCode::SEE_OTHER, to_list("proof_required")));

    // None of the refused navigations reached the machine.
    let opens: Vec<String> = gate.log.opens.lock().unwrap().iter().map(|(_, request)| format!("{} {}", request.method, request.path)).collect();
    assert_eq!(opens, vec!["GET /".to_owned(), "GET /no-such-page".to_owned()], "only the admitted navigations were relayed");
    rig.cleanup().await;
}

/// The Location of the enter navigation for a browser holding the Hub's cookie.
async fn enter_location(rig: &Rig, hub_cookie: &str) -> String {
    rig.proved(hub_cookie).await;
    let (status, headers, body) = rig.enter_navigate(Some(hub_cookie)).await;
    handed_over(status, &headers, &body)
}

/// `POST /api/v0/machines/<unknown>/grant/revoke`: giving up a machine the account holds no
/// access to. The proof gate comes before the route's own 404, so it tells a live proof from none.
async fn revoke_unknown(rig: &Rig, hub_cookie: &str) -> (StatusCode, Bytes) {
    hub_post(rig, "/api/v0/machines/no-such-machine/grant/revoke", hub_cookie, b"{}".to_vec()).await
}

/// A POST of the Hub's own API with the Hub's cookie, as the web client sends it.
async fn hub_post(rig: &Rig, path: &str, hub_cookie: &str, body: Vec<u8>) -> (StatusCode, Bytes) {
    hub_post_from(rig, PEER, path, hub_cookie, body).await
}

/// `hub_post` from the address `peer`.
async fn hub_post_from(rig: &Rig, peer: SocketAddr, path: &str, hub_cookie: &str, body: Vec<u8>) -> (StatusCode, Bytes) {
    let mut request = Request::builder().method("POST").uri(path).header(header::HOST, "127.0.0.1:50590").header("x-drc", "1").header(header::COOKIE, format!("{}={hub_cookie}", sessions::COOKIE_NAME)).body(Body::from(body)).expect("a plain request");
    request.extensions_mut().insert(axum::extract::ConnectInfo(peer));
    let response = rig.app.clone().oneshot(request).await.expect("the router answers");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), MOST).await.expect("a bounded body");
    (status, bytes)
}

#[tokio::test]
async fn enter_answers_303_with_a_one_time_ticket_under_the_public_origin_and_the_page_root_sets_its_cookie() {
    let Some(rig) = rig("tunnel-enter", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.proved(&hub_cookie).await;
    rig.grant().await;

    // The web client's ask: 204, no ticket, nothing cached, no cookie.
    let (status, headers, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{}", String::from_utf8_lossy(&body));
    assert!(headers.get(header::LOCATION).is_none(), "the ask is handed no ticket");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert!(headers.get(header::SET_COOKIE).is_none());
    // The navigation on the Hub's own origin: 303 to the machine's page under the public
    // origin (never a Host a client could spell), with a 32-byte ticket in the query.
    let (status, headers, body) = rig.enter_navigate(Some(&hub_cookie)).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{}", String::from_utf8_lossy(&body));
    let location = headers.get(header::LOCATION).expect("the location").to_str().expect("a location").to_owned();
    let (prefix, ticket) = location.split_once("?ticket=").expect("the ticket rides the query");
    assert_eq!(prefix, format!("{ORIGIN}/m/{}/", rig.machine), "the machine's page root under the public origin");
    assert!(sessions::looks_like_cookie_value(ticket), "32 random bytes, base64url");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert!(headers.get(header::SET_COOKIE).is_none(), "the Hub's Host sets no cookie here");

    // The page root redeems the ticket: its own cookie under the machine's path, and 303
    // to the page root, so the ticket leaves the address bar.
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{}", String::from_utf8_lossy(&body));
    assert_eq!(headers.get(header::LOCATION).unwrap(), format!("/m/{}/", rig.machine).as_str(), "no ticket in the address bar");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let set_cookie = headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie").to_owned();
    let attributes = set_cookie_attributes(&set_cookie);
    assert!(set_cookie.starts_with(&format!("{MACHINE_COOKIE_NAME}=")), "{set_cookie}");
    let cookie = set_cookie_value(&set_cookie);
    assert!(sessions::looks_like_cookie_value(&cookie), "a random token");
    assert!(attributes.contains(&format!("path=/m/{}/", rig.machine)), "the machine's own path: {set_cookie}");
    assert!(attributes.contains(&"httponly".to_owned()), "{set_cookie}");
    assert!(attributes.contains(&"samesite=lax".to_owned()), "{set_cookie}");
    assert!(!attributes.iter().any(|attribute| attribute.starts_with("domain=")), "host-only: no Domain attribute: {set_cookie}");
    assert!(attributes.iter().any(|attribute| attribute.starts_with("max-age=")), "{set_cookie}");
    assert!(body.is_empty(), "nothing to show: the browser follows the redirect");
    assert!(rig.hub.tunnels().take_ticket(ticket).is_none(), "spent: the Hub keeps the ticket no longer");
    // The audit trail's connection records: the machine online from the gate's address (the
    // loopback here), the sign-in, and the page opened by the account from the browser's.
    let account_id = Some(rig.account_id().await);
    let machine = Some(rig.machine.clone());
    let loopback = Some("127.0.0.1".to_owned());
    let browser = Some(PEER.ip().to_string());
    assert_eq!(
        rig.audit().await,
        [
            ("machine.online".to_owned(), "machine".to_owned(), None, None, machine.clone(), loopback),
            ("sign_in.ok".to_owned(), "account".to_owned(), account_id, account_id, None, browser.clone()),
            ("machine.page_opened".to_owned(), "account".to_owned(), account_id, account_id, machine, browser),
        ]
    );

    // A relayed request and a WebSocket upgrade pass with the machine cookie.
    let (status, _, body) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    ws.send(WsMessage::text("over the machine cookie")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("over the machine cookie"));

    // Any other request that carries ?ticket= ignores the parameter: relayed as it is.
    let (status, _, body) = rig.page("GET", "/chunks?ticket=junk", Some(&cookie), &[], Vec::new()).await;
    assert_eq!((status, body.as_ref()), (StatusCode::OK, "first<second>third".as_bytes()));
    rig.cleanup().await;
}

/// The owner's rule of 2026-12-03: opening another machine's DSH needs two-step sign-in on for
/// the account. Off, the account still signs in, but the machine list is locked (19:37: the whole
/// account surface is), the enter route issues no ticket, a machine cookie that worked is refused on the machine's Host, and a ticket issued
/// while on does not redeem; on again, the same cookie works at once. 401 stays first.
#[tokio::test]
async fn opening_a_machine_needs_two_step_sign_in_on() {
    let Some(rig) = rig("tunnel-totp", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.grant().await;
    // The page reads the flag from its session, and with it on the enter route issues a ticket
    // and the machine cookie relays.
    let (status, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!((status, whoami["totpEnabled"].as_bool()), (StatusCode::OK, Some(true)), "{whoami}");
    let machine_cookie = rig.machine_cookie(&hub_cookie).await;
    let (status, _, body) = rig.page("GET", "/", Some(&machine_cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));

    // Off: the password alone signs in again (a code is ignored), the session says so, and the
    // lists stay readable.
    rig.totp_off().await;
    let (status, body, plain) = rig.login_cookie(json!({ "account": rig.name, "password": PASSWORD })).await;
    assert_eq!(status, StatusCode::OK, "the login path is unchanged without the factor: {body}");
    let plain = plain.expect("the session cookie");
    let (status, whoami) = rig.hub_get("/api/v0/whoami", &plain).await;
    assert_eq!((status, whoami["totpEnabled"].as_bool()), (StatusCode::OK, Some(false)), "{whoami}");
    let (status, body) = rig.hub_get("/api/v0/machines", &plain).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "the owner's rule of 19:37: the account routes are locked alike, so pairing a machine waits too");

    // ...but nothing opens: the enter route refuses before the grant (the account holds one),
    // and the machine (online): 403, no ticket.
    let (status, headers, body) = rig.enter(Some(&plain)).await;
    let json: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!((status, json["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{json}");
    assert_eq!(json["message"], "Turn on two-step sign-in or register a passkey (Sign-in security, /security) before opening a machine");
    assert!(headers.get(header::LOCATION).is_none(), "no ticket is issued");
    // The machine cookie that worked is refused on the machine's Host, as JSON like the other
    // refusals there.
    let (status, _, body) = rig.page("GET", "/", Some(&machine_cookie), &[], Vec::new()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "second_factor_required".to_owned()), "a machine cookie stops working the moment the factor is turned off");
    // A ticket issued while on does not redeem once off, and is spent like every attempt.
    rig.totp_on().await;
    let location = enter_location(&rig, &hub_cookie).await;
    rig.totp_off().await;
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "second_factor_required".to_owned()));
    assert!(headers.get(header::SET_COOKIE).is_none(), "no machine cookie");
    // With the factor on, a login without a code is refused; a stranger without a session is
    // 401 before anything else, factor or not.
    rig.totp_on().await;
    let (status, body) = rig.login(json!({ "account": rig.name, "password": PASSWORD })).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("totp_required")), "{body}");
    rig.totp_off().await;
    let (status, _, body) = rig.enter(None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "401 stays first");
    let (status, code) = rig.refusal("/", None).await;
    assert_eq!((status, code), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()));

    // On again: the same machine cookie works at once (the flag is read on every request).
    rig.totp_on().await;
    let (status, _, body) = rig.page("GET", "/", Some(&machine_cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    rig.cleanup().await;
}

#[tokio::test]
async fn a_ticket_works_once_within_its_time_and_for_its_machine_only() {
    let Some(rig) = rig("tunnel-ticket", TunnelConfig { ticket_ttl: Duration::from_millis(300), ..TunnelConfig::default() }).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.grant().await;

    // Used once: the second redemption of the same ticket is refused, and sets nothing.
    let location = enter_location(&rig, &hub_cookie).await;
    let (status, _, _) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()), "a ticket is single use");
    assert!(headers.get(header::SET_COOKIE).is_none());

    // Expired: refused the same way.
    let location = enter_location(&rig, &hub_cookie).await;
    tokio::time::sleep(Duration::from_millis(450)).await;
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()), "a ticket expires");
    assert!(headers.get(header::SET_COOKIE).is_none());

    // Another machine's page cannot redeem it: the attempt spends the ticket as well.
    let location = enter_location(&rig, &hub_cookie).await;
    let elsewhere = location.replace(&format!("/m/{}/", rig.machine), "/m/another-machine/");
    let (status, _, body) = rig.redeem(&elsewhere, None, None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()));
    let (status, _, body) = rig.redeem(&location, None, None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()), "spent by the refusal");

    // Bound to the Hub session that asked for it (the design's section 3): a redemption
    // without that session, or under another session, sets nothing and spends the ticket.
    let location = enter_location(&rig, &hub_cookie).await;
    let (status, headers, body) = rig.redeem_with(PEER, &location, None, None, None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()), "no Hub session on the redemption");
    assert!(headers.get(header::SET_COOKIE).is_none());
    let (status, _, body) = rig.redeem_with(PEER, &location, None, None, Some(&rig.cookie().await)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()), "spent by the refusal");
    let location = enter_location(&rig, &hub_cookie).await;
    let (status, headers, body) = rig.redeem_with(PEER, &location, None, None, Some(&rig.cookie().await)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()), "another Hub session on the redemption");
    assert!(headers.get(header::SET_COOKIE).is_none());

    // The page root with a ticket the Hub never issued: a stranger's well-formed value is
    // refused, anything else is not a redemption and is relayed (to a 401 without a cookie).
    let stranger = sessions::new_cookie_value();
    let (status, _, body) = rig.page("GET", &format!("/?ticket={stranger}"), None, &[], Vec::new()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()));
    let (status, _, body) = rig.page("GET", "/?ticket=junk", None, &[], Vec::new()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "not a redemption: relayed");
    rig.cleanup().await;
}

#[tokio::test]
async fn entering_again_under_another_session_replaces_the_machine_cookie() {
    let Some(rig) = rig("tunnel-reenter", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let first = rig.cookie().await;
    rig.grant().await;
    let second = rig.cookie().await;
    let cookie = rig.machine_cookie(&first).await;
    assert_eq!(rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await.0, StatusCode::OK);

    // The browser holding the cookie enters again under another Hub session: the Hub binds
    // the new session to the machine and the old cookie names nothing from then on.
    let location = enter_location(&rig, &second).await;
    let (status, headers, _) = rig.redeem(&location, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let replaced = set_cookie_value(headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie"));
    assert_ne!(replaced, cookie, "a fresh token");
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "the replaced cookie is nobody's");
    assert_eq!(rig.page("GET", "/", Some(&replaced), &[], Vec::new()).await.0, StatusCode::OK);
    rig.cleanup().await;
}

/// The account changes its own password (2026-12-05) from one session: every other session of
/// the account ends at once - its machine cookies fail and their streams close with `revoked` -
/// and the session that changed it keeps its machine cookie. The change needs a single-use proof.
#[tokio::test]
async fn changing_the_password_ends_the_other_sessions_and_closes_their_streams() {
    let Some(rig) = rig("tunnel-password", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let elsewhere = rig.cookie().await;
    let here = rig.cookie().await;
    rig.grant().await;
    let other_cookie = rig.machine_cookie(&elsewhere).await;
    let own_cookie = rig.machine_cookie(&here).await;
    let (mut ws, status) = browser_ws(&rig, "/ws", &other_cookie).await;
    assert_eq!(status, 101);
    ws.send(WsMessage::text("live")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("live"));
    let (status, _, mut endless) = rig.page_stream("/never-ends", &other_cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(endless.next().await.expect("a first chunk").expect("a chunk").len() > 0);

    let new_password = "another correct horse battery";
    let change = json!({ "password": new_password }).to_string().into_bytes();
    // A short password is refused before the proof; without a proof nothing changes.
    let (status, body) = hub_post(&rig, "/api/v0/account/password", &here, json!({ "password": "short" }).to_string().into_bytes()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::BAD_REQUEST, "invalid_request".to_owned()), "{}", String::from_utf8_lossy(&body));
    let (status, body) = hub_post(&rig, "/api/v0/account/password", &here, change.clone()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "{}", String::from_utf8_lossy(&body));
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["message"], "Confirm it is you before changing your password");
    // A remembered proof does not cover it: the change asks for a single-use one.
    rig.proved(&here).await;
    let (status, body) = hub_post(&rig, "/api/v0/account/password", &here, change.clone()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "a remembered proof: {}", String::from_utf8_lossy(&body));
    let (status, proof) = rig.prove(&here, None).await;
    assert_eq!(status, StatusCode::OK, "{proof}");
    let (status, body) = hub_post(&rig, "/api/v0/account/password", &here, change.clone()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["otherSessionsEnded"], 1);

    // The other session's streams close and its cookies fail; this session's machine cookie stays.
    let (code, reason) = browser_close(&mut ws).await;
    assert_eq!(code, 1008);
    assert!(reason.contains("session ended"), "{reason}");
    match tokio::time::timeout(WAIT, endless.next()).await.expect("the endless body ends within the wait") {
        Some(Err(_)) => {}
        other => panic!("a closed stream is a truncated body, never a clean end: {other:?}"),
    }
    gate.until(|log| log.closes.lock().unwrap().iter().filter(|(_, reason)| reason.code == CloseCode::Revoked).count() >= 2).await;
    assert_eq!(rig.refusal("/", Some(&other_cookie)).await, (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()));
    let (status, _) = rig.hub_get("/api/v0/whoami", &elsewhere).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the other Hub session ended");
    let (status, _, _) = rig.page("GET", "/", Some(&own_cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "the session that changed it keeps its machine");
    // The old password no longer signs in; the new one does.
    let (status, body) = rig.login(json!({ "account": rig.name, "password": PASSWORD, "totp": "000000" })).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("bad_credentials")), "{body}");
    rig.login_with(new_password).await;
    rig.cleanup().await;
}

#[tokio::test]
async fn an_ended_hub_session_fails_on_every_host_and_closes_the_streams() {
    let Some(rig) = rig("tunnel-session", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.grant().await;
    let cookie = rig.machine_cookie(&hub_cookie).await;
    let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    ws.send(WsMessage::text("live")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("live"));

    // The Hub session ends (logout here): both cookies name it, so both Hosts refuse.
    let (status, _) = hub_post(&rig, "/api/v0/logout", &hub_cookie, Vec::new()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (code, reason) = browser_close(&mut ws).await;
    assert_eq!(code, 1008);
    assert!(reason.contains("session ended"), "{reason}");
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.code == CloseCode::Revoked)).await;
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "the machine cookie names the ended session");
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()));
    rig.cleanup().await;
}

#[tokio::test]
async fn the_machines_route_lists_the_granted_machines_with_their_tunnel() {
    let Some(rig) = rig("tunnel-machines", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    rig.grant().await;
    let list = |cookie: &str| {
        let app = rig.app.clone();
        let cookie = cookie.to_owned();
        async move {
            let mut request = Request::builder().uri("/api/v0/machines").header(header::HOST, "127.0.0.1:50590").header(header::COOKIE, format!("{}={cookie}", sessions::COOKIE_NAME)).body(Body::empty()).expect("a plain request");
            request.extensions_mut().insert(axum::extract::ConnectInfo(PEER));
            let response = app.oneshot(request).await.expect("the router answers");
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 1 << 20).await.expect("a bounded body");
            (status, serde_json::from_slice::<Value>(&bytes).expect("JSON"))
        }
    };
    let (status, body) = list(&cookie).await;
    assert_eq!(status, StatusCode::OK);
    let machines = body["machines"].as_array().expect("an array");
    assert_eq!(machines.len(), 1, "{body}");
    assert_eq!(machines[0]["id"], rig.machine);
    assert_eq!(machines[0]["enter"], format!("/api/v0/machines/{}/enter", rig.machine), "the enter URL the web client links to");
    assert_eq!(machines[0]["online"], false, "no tunnel yet");
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let (status, body) = list(&cookie).await;
    assert_eq!(status, StatusCode::OK);
    let machines = body["machines"].as_array().expect("an array");
    assert_eq!(machines[0]["online"], true);
    assert_eq!(machines[0]["name"], "The fake gate's machine");
    assert_eq!(machines[0]["capabilities"]["dsh"], "test");
    let (status, _) = list("not-a-session").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    rig.cleanup().await;
}

#[tokio::test]
async fn a_machine_name_persists_past_the_hubs_memory() {
    let Some(rig) = rig("tunnel-name", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.grant().await;
    // The register upserted the announced name into the machines table.
    let stored: String = sqlx::query_scalar("SELECT name FROM machines WHERE machine_id = $1")
        .bind(&rig.machine)
        .fetch_one(&rig.admin)
        .await
        .expect("the name is persisted");
    assert_eq!(stored, "The fake gate's machine");
    let (status, body) = rig.hub_get("/api/v0/machines", &hub_cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let machines = body["machines"].as_array().expect("an array");
    let row = machines.iter().find(|m| m["id"].as_str() == Some(rig.machine.as_str())).expect("the granted machine is listed");
    assert_eq!(row["name"], "The fake gate's machine");
    assert_eq!(row["online"], true);
    // The Hub's memory loses the machine (a restart, or the machine removed): the persisted
    // name still shows, not the raw id.
    let _ = rig.hub.tunnels().forget_machine(&rig.machine);
    let (status, body) = rig.hub_get("/api/v0/machines", &hub_cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let machines = body["machines"].as_array().expect("an array");
    let row = machines.iter().find(|m| m["id"].as_str() == Some(rig.machine.as_str())).expect("the granted machine is listed");
    assert_eq!(row["name"], "The fake gate's machine", "the persisted name survives the Hub's memory");
    assert_eq!(row["online"], false);
    drop(gate);
    rig.cleanup().await;
}


/// Open a gate socket, send `hello`, and return the split socket.
async fn gate_socket(rig: &Rig, hello: &Value) -> (WsSink, WsStream) {
    let (ws, status, _) = connect(rig.addr, "/tunnel", &[]).await.expect("the /tunnel upgrade opens");
    assert_eq!(status, 101);
    let (mut sink, stream) = ws.split();
    sink.send(WsMessage::text(hello.to_string())).await.expect("the hello is sent");
    (sink, stream)
}

/// The live allowlist row of a device, if any.
async fn allowlisted(rig: &Rig, device: &str) -> Option<(String, String)> {
    sqlx::query_as("SELECT label, added_by FROM device_allowlist WHERE device_id = $1 AND revoked_at IS NULL").bind(device).fetch_optional(&rig.admin).await.unwrap()
}

/// Opening a machine needs a fresh proof of a second factor of this session, from the same
/// A trusted device (owner decision of 2026-12-16, which replaced the ten minutes of
/// 2026-12-03 20:45): seven days of enters, revokes and renewals without a fresh proof. The
/// trust lives with the session's row, not in the Hub's memory - an account store built anew
/// over the same rows (what a Hub restart does) sees it - and it carries the session on: at its
/// end whoami says null, the enter asks again, and the browser is still signed in for the
/// regular twelve hours, so what it meets is the proof dialog, not a sign-in. The machine cookie
/// of a page it opened follows the trust (Q1 of 2026-12-16): the page works to the trust's last
/// day with the cookie it was given, and the Hub ends that cookie with the trust.
#[tokio::test]
async fn a_trusted_device_opens_for_seven_days_and_its_session_outlives_the_trust() {
    let Some(rig) = rig("tunnel-trust", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.grant().await;
    let (status, proof) = rig.prove(&hub_cookie, Some(true)).await;
    let proved_at = rig.hub.now_ms();
    assert_eq!((status, proof["validForMs"].as_u64(), proof["remember"].as_bool()), (StatusCode::OK, Some(TRUSTED_WINDOW_MS), Some(true)), "{proof}");
    // An account store built anew over the same rows, as after a Hub restart, with no proof in
    // memory: the trust is still there.
    let restarted = Accounts::new(rig.admin.clone(), PasswordPolicy::TEST, {
        let now = rig.now.clone();
        Arc::new(move || now.load(Ordering::SeqCst)) as dsh_remote_hub::hub::Clock
    });
    let live = restarted.whoami_hash(&sessions::token_hash(&hub_cookie)).await.expect("the session outlives a Hub restart");
    assert_eq!(live.trusted_until(PEER.ip(), rig.hub.now_ms()), Some(proved_at + TRUSTED_WINDOW_MS), "the trust lives with the session's row");
    // The machine cookie of the page it opens now follows the trust: seven days, not the cap.
    let (status, headers, body) = rig.enter_navigate(Some(&hub_cookie)).await;
    let location = handed_over(status, &headers, &body);
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "the redemption redirects to the page root: {}", String::from_utf8_lossy(&body));
    let set_cookie = headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie").to_owned();
    assert_eq!(max_age_of(&set_cookie), 7 * 24 * 3600, "as long as the trust: {set_cookie}");
    let machine_cookie = set_cookie_value(&set_cookie);
    // A day short of the seven: no fresh proof, and the page's own cookie, six days old, still
    // works - no enter again.
    rig.now.fetch_add(TRUSTED_WINDOW_MS - 24 * 3600_000, Ordering::SeqCst);
    let (status, _, body) = rig.page("GET", "/", Some(&machine_cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "six days later, the cookie given on day one: {}", String::from_utf8_lossy(&body));
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "six days later: {}", String::from_utf8_lossy(&body));
    // Seven days: whoami says null, the enter asks again, and the session is still signed in
    // until the trust's end and the regular twelve hours more.
    rig.now.fetch_add(24 * 3600_000, Ordering::SeqCst);
    let (status, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!(status, StatusCode::OK, "signed in still: {whoami}");
    assert_eq!((whoami["rememberedProofUntil"].clone(), whoami["sessionExpiresAt"].as_u64()), (Value::Null, Some(proved_at + TRUSTED_WINDOW_MS + 12 * 3600_000)), "{whoami}");
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "seven days later");
    let (status, _, body) = rig.page("GET", "/", Some(&machine_cookie), &[], Vec::new()).await;
    assert_eq!((status, error_of(&body).as_str()), (StatusCode::UNAUTHORIZED, "unauthenticated"), "the Hub ends the cookie with the trust: {}", String::from_utf8_lossy(&body));
    rig.cleanup().await;
}

/// Opening a machine needs a fresh proof of a second factor from the same
/// IP (the owner's design review of 2026-12-03 20:05, refined at 20:45): `POST /api/v0/prove`
/// with an authenticator code - single-use by default (`remember` absent: the next gated
/// action spends it, and it lapses after sixty seconds), or a trusted device (`remember: true`:
/// seven days for every gated action, and whoami reports it as `rememberedProofUntil`; owner
/// decision of 2026-12-16, which replaced the ten minutes; its end is the next test). Giving up
/// a machine is gated alike. A proof of another IP counts for itself only: it opens nothing
/// here, and the cookie of this browser answers `ip_changed` there; a ticket redeems from the IP that entered only; the device that
/// entered keeps its cookie after the proof ended (it guards opening, not using).
#[tokio::test]
async fn opening_a_machine_needs_a_fresh_proof_of_a_second_factor_from_the_same_ip() {
    let Some(rig) = rig("tunnel-proof", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.grant().await;
    // The sign-in's own proof of one Open lapses first (the next test).
    rig.now.fetch_add(SIGN_IN_WINDOW_MS, Ordering::SeqCst);
    let proof_message = "Confirm it is you before opening a machine: enter an authenticator code or use a passkey";
    let revoke_unknown = || revoke_unknown(&rig, &hub_cookie);
    // No proof yet: whoami says null, and the enter is refused before the grant (the account
    // holds one) and the machine (online): no ticket. The revoke route is gated
    // alike, before its own answer.
    let (status, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!((status, whoami["rememberedProofUntil"].clone()), (StatusCode::OK, Value::Null), "{whoami}");
    let (status, headers, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "{}", String::from_utf8_lossy(&body));
    let json: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(json["message"], proof_message);
    assert!(headers.get(header::LOCATION).is_none(), "no ticket without a proof");
    let (status, body) = revoke_unknown().await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "giving up a machine is gated alike: {}", String::from_utf8_lossy(&body));
    // The default (remember absent) is single-use: sixty seconds, whoami reports nothing. The
    // web client asks first and then follows with the navigation: the ask only looks at the proof
    // and is handed no ticket, however often it comes; the navigation spends the proof and gets
    // the one ticket - then the enter and the revoke are refused again. The machine cookie that
    // was issued keeps working.
    let (status, proof) = rig.prove(&hub_cookie, None).await;
    let proved_at = rig.hub.now_ms();
    assert_eq!((status, proof["provedAt"].as_u64(), proof["validForMs"].as_u64(), proof["remember"].as_bool(), proof["factor"].as_str()), (StatusCode::OK, Some(proved_at), Some(SINGLE_USE_WINDOW_MS), Some(false), Some("totp")), "{proof}");
    let (_, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!(whoami["rememberedProofUntil"], Value::Null, "a single-use proof is reported to no one: {whoami}");
    for n in 0..3 {
        let (status, headers, body) = rig.enter(Some(&hub_cookie)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "ask {n} passes and spends nothing: {}", String::from_utf8_lossy(&body));
        assert!(headers.get(header::LOCATION).is_none(), "ask {n} is handed no ticket");
    }
    let (status, headers, body) = rig.enter_navigate(Some(&hub_cookie)).await;
    let location = handed_over(status, &headers, &body);
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{}", String::from_utf8_lossy(&body));
    let cookie = set_cookie_value(headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie"));
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "the next enter finds the proof spent by the navigation");
    let (status, body) = revoke_unknown().await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "spent by the enter: {}", String::from_utf8_lossy(&body));
    let (status, _, _) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "the machine cookie relays: {}", String::from_utf8_lossy(&body));
    // No navigation followed: a single-use proof lapses after sixty seconds (live to the last
    // millisecond). The cookie that was issued keeps working: the proof guards opening, not using.
    rig.prove(&hub_cookie, None).await;
    rig.now.fetch_add(SINGLE_USE_WINDOW_MS, Ordering::SeqCst);
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "lapsed after sixty seconds");
    let (status, _, _) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "the machine cookie outlives the proof");
    rig.prove(&hub_cookie, Some(false)).await;
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the ask passes: {}", String::from_utf8_lossy(&body));
    rig.now.fetch_add(SINGLE_USE_WINDOW_MS - 1, Ordering::SeqCst);
    // The ask did not spend it: remember=false in so many words is single-use alike, live to the last millisecond.
    let (status, headers, body) = rig.enter_navigate(Some(&hub_cookie)).await;
    handed_over(status, &headers, &body);
    let (status, headers, _) = rig.enter_navigate(Some(&hub_cookie)).await;
    assert_eq!((status, headers.get(header::LOCATION).and_then(|value| value.to_str().ok())), (StatusCode::SEE_OTHER, Some(format!("/machines?machine={}&reason=proof_required", rig.machine).as_str())), "the second navigation finds it spent");
    // A trusted device (opt-in): every gated action for seven days - several enters, giving up a
    // machine past the proof gate (404 for the unknown machine, its own answer) - and whoami
    // reports it. (Its end is the next test: seven days would outdate the machine cookie here.)
    let (status, proof) = rig.prove(&hub_cookie, Some(true)).await;
    let proved_at = rig.hub.now_ms();
    assert_eq!((status, proof["validForMs"].as_u64(), proof["remember"].as_bool()), (StatusCode::OK, Some(TRUSTED_WINDOW_MS), Some(true)), "{proof}");
    let (_, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!(whoami["rememberedProofUntil"], proved_at + TRUSTED_WINDOW_MS, "{whoami}");
    for n in 0..2 {
        let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "ask {n}: {}", String::from_utf8_lossy(&body));
        let (status, headers, body) = rig.enter_navigate(Some(&hub_cookie)).await;
        handed_over(status, &headers, &body);
    }
    let (status, body) = revoke_unknown().await;
    assert_eq!((status, error_of(&body)), (StatusCode::NOT_FOUND, "machine_not_found".to_owned()), "past the proof gate to the route's own answer: {}", String::from_utf8_lossy(&body));
    // Another IP proves for itself (a trusted device): it opens nothing here, and the cookie of this
    // device answers ip_changed there. A ticket redeems from the IP that entered only (it is
    // spent either way).
    let (status, _) = rig.prove_from(PEER2, &hub_cookie, Some(true)).await;
    assert_eq!(status, StatusCode::OK, "the other IP proves for itself");
    let (_, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!(whoami["rememberedProofUntil"], Value::Null, "a proof from another IP does not count here: {whoami}");
    let (_, whoami) = rig.hub_get_from(PEER2, "/api/v0/whoami", &hub_cookie).await;
    assert!(whoami["rememberedProofUntil"].is_u64(), "and it counts there: {whoami}");
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()));
    let (status, _, body) = rig.page_from(PEER2, "GET", "/", Some(&format!("{MACHINE_COOKIE_NAME}={cookie}")), &[], Vec::new()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "ip_changed".to_owned()), "{}", String::from_utf8_lossy(&body));
    let location = {
        let (status, headers, body) = rig.enter_from(PEER2, Some(&hub_cookie), true).await;
        handed_over(status, &headers, &body)
    };
    let (status, _, body) = rig.redeem(&location, None, None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "ip_changed".to_owned()), "{}", String::from_utf8_lossy(&body));
    let (status, _, body) = rig.redeem_from(PEER2, &location, None, None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "bad_ticket".to_owned()), "spent by the other IP's attempt");
    rig.cleanup().await;
}

/// The sign-in is the proof of its first Open (owner decision of 2026-12-15). The code a password
/// sign-in took cannot be entered again - its step is spent - so the first Open after a sign-in
/// waited for the authenticator's next code. A sign-in that verified the code now proves it for
/// the new session from its IP: whoami reports `signInProofUntil`; the ask passes and spends
/// nothing; the navigation is handed the page and spends it; the next Open asks again. It covers
/// no other gated action, opens nothing from another IP, lapses after sixty seconds, and a
/// password alone (an account whose factor is a passkey) proves nothing.
#[tokio::test]
async fn a_sign_in_with_a_code_opens_one_machine_without_a_second_code() {
    let Some(rig) = rig("tunnel-sign-in-proof", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    rig.grant().await;
    let hub_cookie = rig.cookie().await;
    let signed_in_at = rig.hub.now_ms();
    let (status, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!((status, whoami["signInProofUntil"].as_u64(), whoami["rememberedProofUntil"].clone()), (StatusCode::OK, Some(signed_in_at + SIGN_IN_WINDOW_MS), Value::Null), "{whoami}");
    // Nothing but an Open: giving up a machine and turning two-step sign-in off still ask, and
    // take nothing of it.
    let (status, body) = revoke_unknown(&rig, &hub_cookie).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "a revoke: {}", String::from_utf8_lossy(&body));
    let (status, body) = hub_post(&rig, "/api/v0/totp/disable", &hub_cookie, b"{}".to_vec()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "a factor change: {}", String::from_utf8_lossy(&body));
    // Another IP has no proof: the ask is refused there, and whoami there says null.
    let (status, _, body) = rig.enter_from(PEER2, Some(&hub_cookie), false).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "another IP: {}", String::from_utf8_lossy(&body));
    let (_, whoami) = rig.hub_get_from(PEER2, "/api/v0/whoami", &hub_cookie).await;
    assert_eq!(whoami["signInProofUntil"], Value::Null, "another IP: {whoami}");
    // The ask passes and takes nothing, however often; the navigation is handed the page.
    for n in 0..2 {
        let (status, headers, body) = rig.enter(Some(&hub_cookie)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "ask {n}: {}", String::from_utf8_lossy(&body));
        assert!(headers.get(header::LOCATION).is_none(), "ask {n} is handed no ticket");
    }
    let (_, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!(whoami["signInProofUntil"].as_u64(), Some(signed_in_at + SIGN_IN_WINDOW_MS), "the refusals and the asks took nothing: {whoami}");
    let (status, headers, body) = rig.enter_navigate(Some(&hub_cookie)).await;
    let location = handed_over(status, &headers, &body);
    let (status, headers, body) = rig.redeem(&location, None, None).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{}", String::from_utf8_lossy(&body));
    let cookie = set_cookie_value(headers.get(header::SET_COOKIE).expect("the machine cookie").to_str().expect("a cookie"));
    let (status, _, _) = rig.page("GET", "/", Some(&cookie), &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "the machine's page");
    // Spent by that navigation: whoami says null, and the next Open asks for a code.
    let (_, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!(whoami["signInProofUntil"], Value::Null, "spent: {whoami}");
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "one Open only");
    let (status, headers, _) = rig.enter_navigate(Some(&hub_cookie)).await;
    assert_eq!((status, headers.get(header::LOCATION).and_then(|value| value.to_str().ok())), (StatusCode::SEE_OTHER, Some(format!("/machines?machine={}&reason=proof_required", rig.machine).as_str())), "a second navigation lands on the list");
    // It lapses after sixty seconds, live to the last millisecond.
    let hub_cookie = rig.cookie().await;
    rig.now.fetch_add(SIGN_IN_WINDOW_MS - 1, Ordering::SeqCst);
    let (status, headers, body) = rig.enter_navigate(Some(&hub_cookie)).await;
    handed_over(status, &headers, &body);
    let hub_cookie = rig.cookie().await;
    rig.now.fetch_add(SIGN_IN_WINDOW_MS, Ordering::SeqCst);
    let (_, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!(whoami["signInProofUntil"], Value::Null, "lapsed: {whoami}");
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "lapsed after sixty seconds");
    // A password alone proves nothing: two-step sign-in off, a passkey the account's factor.
    rig.totp_off().await;
    sqlx::query("INSERT INTO passkeys (account_id, credential_id, credential, public_key, algorithm, name) VALUES ($1, decode(md5($2::text), 'hex'), '{}'::jsonb, '{}'::jsonb, 'Ed25519', 'Test key')").bind(rig.account_id().await).bind(&rig.name).execute(&rig.admin).await.expect("a passkey row");
    let hub_cookie = rig.cookie().await;
    let (_, whoami) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!((whoami["secondFactorOn"].as_bool(), whoami["signInProofUntil"].clone()), (Some(true), Value::Null), "{whoami}");
    let (status, _, body) = rig.enter(Some(&hub_cookie)).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "a password alone: {}", String::from_utf8_lossy(&body));
    rig.cleanup().await;
}

/// The join ticket (2026-12-03, owner decision: one command with a pasted link instead of an
/// administrator's grant command). The issue route answers the clear ticket once (hashed at
/// rest) to a signed-in account with two-step sign-in on; a gate's hello that carries it
/// registers its key as a machine (its allowlist row names the account) and grants nothing yet (the evening
/// decision: the account confirms the matching code first); the confirmation writes the access
/// and the gate is told `machine-confirmed`; the same ticket again or an expired one closes
/// 1008 `bad_join_ticket` and registers nothing; a registered key ignores it; a key without a
/// ticket behaves as before. There is no level (the evening decision): a `level` in the body
/// is read and ignored.
#[tokio::test]
async fn a_join_ticket_registers_a_new_machine_and_the_confirmation_grants_the_account() {
    let Some(rig) = rig("tunnel-join", TunnelConfig::default()).await else { return };
    let hub_cookie = rig.cookie().await;
    let now = rig.hub.now_ms();
    // The issue route: the clear ticket once, the add page's URL, hashed at rest. A `level`
    // is accepted and ignored (A6 of the local simulation).
    let (status, body) = hub_post(&rig, "/api/v0/machines/join", &hub_cookie, json!({ "name": "Lead's laptop", "level": "operate" }).to_string().into_bytes()).await;
    let json: Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(status, StatusCode::OK, "{json}");
    let ticket = json["ticket"].as_str().expect("the ticket").to_owned();
    assert!(sessions::looks_like_cookie_value(&ticket), "32 random bytes, base64url: {ticket}");
    assert_eq!(json["url"], format!("{ORIGIN}/add#ticket={ticket}"), "the link carries the ticket only, and no matching code (Q5)");
    assert!(json.get("matchCode").is_none(), "no code before a key took the ticket: {json}");
    let join_id = machine_join::join_id(&sessions::token_hash(&ticket));
    assert_eq!(json["joinId"], join_id, "the name the pending row repeats");
    assert_eq!(json["expiresAt"], now + machine_join::LIFETIME_MS);
    let account_id = rig.account_id().await;
    let row: (Vec<u8>, i64, Option<String>, Option<i64>) = sqlx::query_as("SELECT ticket_hash, account_id, name_hint, used_at_ms FROM machine_join_tickets WHERE account_id = $1").bind(account_id).fetch_one(&rig.admin).await.unwrap();
    assert_eq!(row, (sessions::token_hash(&ticket).to_vec(), account_id, Some("Lead's laptop".to_owned()), None), "the table keeps the SHA-256 only, and no level");
    // Any other level is accepted alike (ignored); the factor off is 403.
    let (status, body) = hub_post(&rig, "/api/v0/machines/join", &hub_cookie, br#"{"level":"root"}"#.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let root: String = serde_json::from_slice::<Value>(&body).unwrap()["ticket"].as_str().unwrap().to_owned();
    sqlx::query("DELETE FROM machine_join_tickets WHERE ticket_hash = $1").bind(sessions::token_hash(&root).as_slice()).execute(&rig.admin).await.unwrap();
    rig.totp_off().await;
    let (status, body) = hub_post(&rig, "/api/v0/machines/join", &hub_cookie, b"{}".to_vec()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "second_factor_required".to_owned()));
    rig.totp_on().await;
    // A new key's hello with the ticket: welcome, the machine frame, tunnel-ready; the key is
    // on the allowlist, nothing is granted yet, the machine is listed as pending.
    let key = Key::new(71);
    let (mut sink, mut stream) = gate_socket(&rig, &key.gate_hello(&rig.machine, 1, rig.hub.now_ms(), Some(&ticket))).await;
    text_frame(&mut stream, "welcome").await;
    sink.send(WsMessage::text(serde_json::to_string(&ConnectionMessage::machine(rig.machine.clone(), "Joined laptop", json!({ "dsh": "test" }))).expect("serializes"))).await.expect("sent");
    assert_eq!(text_frame(&mut stream, "tunnel-ready").await["t"], "tunnel-ready");
    assert!(rig.hub.tunnels().machine(&rig.machine).is_some_and(|machine| machine.name == "Joined laptop" && machine.online), "the machine frame names it");
    // added_by names the account whose ticket registered it (the registrar of a machine revoke).
    assert_eq!(allowlisted(&rig, &rig.machine).await, Some(("Lead's laptop".to_owned(), rig.name.clone())));
    assert_eq!(machine_grants::lookup(&rig.admin, &rig.machine, account_id, rig.hub.now_ms()).await.unwrap(), machine_grants::Decision::None, "no access before the confirmation");
    let used: Option<i64> = sqlx::query_scalar("SELECT used_at_ms FROM machine_join_tickets WHERE account_id = $1").bind(account_id).fetch_one(&rig.admin).await.unwrap();
    assert!(used.is_some(), "the ticket is spent");
    // The code binds the ticket and the key that took it (Q5): the list shows that one; the
    // code another key would have made (the owner's plugin, when a stranger took the link) is
    // refused, as is a code computed from the ticket alone.
    let code = machine_join::match_code(&sessions::token_hash(&ticket), &key.bytes());
    let (_, listed) = rig.hub_get("/api/v0/machines", &hub_cookie).await;
    assert_eq!((listed["machines"][0]["pending"].as_bool(), listed["machines"][0]["matchCode"].as_str(), listed["machines"][0]["enter"].as_str()), (Some(true), Some(code.as_str()), None), "{listed}");
    assert_eq!(listed["machines"][0]["joinId"], join_id, "{listed}");
    let other = machine_join::match_code(&sessions::token_hash(&ticket), &Key::new(99).bytes());
    assert_ne!(other, code);
    let hash = sessions::token_hash(&ticket);
    let ticket_only = format!("{:06}", u32::from_be_bytes([0, hash[0], hash[1], hash[2]]) % 1_000_000);
    for wrong in [other, ticket_only] {
        if wrong == code {
            continue;
        }
        let (status, body) = hub_post(&rig, "/api/v0/machines/join/confirm", &hub_cookie, json!({ "machineId": rig.machine, "matchCode": wrong }).to_string().into_bytes()).await;
        assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "match_code_wrong".to_owned()), "{wrong}");
    }
    // The confirmation with the matching code: the access is written (90 days by default)
    // and the gate is told over its tunnel.
    let (status, body) = hub_post(&rig, "/api/v0/machines/join/confirm", &hub_cookie, json!({ "machineId": rig.machine, "matchCode": code }).to_string().into_bytes()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let confirmed = text_frame(&mut stream, "machine-confirmed").await;
    assert!(confirmed["grantExpiresAtMs"].as_u64().unwrap() > rig.hub.now_ms() + 89 * 86_400_000, "{confirmed}");
    assert_eq!(machine_grants::lookup(&rig.admin, &rig.machine, account_id, rig.hub.now_ms()).await.unwrap(), machine_grants::Decision::Granted { expires_at_ms: confirmed["grantExpiresAtMs"].as_i64() });
    let (_, listed) = rig.hub_get("/api/v0/machines", &hub_cookie).await;
    assert_eq!((listed["machines"][0]["enter"].as_str(), listed["machines"][0]["pending"].as_bool()), (Some(format!("/api/v0/machines/{}/enter", rig.machine).as_str()), Some(false)), "{listed}");
    assert!(listed["machines"][0].get("level").is_none(), "no level in the list: {listed}");
    // The audit trail of the pairing: the two links (the refused third wrote nothing), the
    // machine's join and its tunnel, each wrong code, and the confirmation.
    let kinds: Vec<(String, String)> = rig.audit().await.into_iter().filter(|row| row.0 != "sign_in.ok").map(|row| (row.0, row.1)).collect();
    let wrong_codes = kinds.iter().filter(|(kind, _)| kind == "machine.rejected").count();
    assert!((1..=2).contains(&wrong_codes), "{kinds:?}");
    let mut expected: Vec<(String, String)> = [("machine.link_issued", "account"), ("machine.link_issued", "account"), ("machine.joined", "machine"), ("machine.online", "machine")].iter().map(|(k, a)| ((*k).to_owned(), (*a).to_owned())).collect();
    expected.extend(std::iter::repeat_n(("machine.rejected".to_owned(), "account".to_owned()), wrong_codes));
    expected.push(("machine.confirmed".to_owned(), "account".to_owned()));
    assert_eq!(kinds, expected);
    let named: Value = sqlx::query_scalar("SELECT detail FROM audit_events WHERE kind = 'machine.link_issued' AND subject_account_id = $1 ORDER BY id LIMIT 1").bind(account_id).fetch_one(&rig.admin).await.unwrap();
    assert_eq!(named["name"], "Lead's laptop", "{named}");
    let joined: (Option<i64>, Option<String>) = sqlx::query_as("SELECT subject_account_id, machine_label FROM audit_events WHERE kind = 'machine.joined' AND machine_id = $1").bind(&rig.machine).fetch_one(&rig.admin).await.unwrap();
    assert_eq!(joined, (Some(account_id), Some("Lead's laptop".to_owned())), "the machine joined under the link's account, with the label it was given");
    // Once the machine announced its name, its records carry that name, the one the machine list
    // shows; a wrong code names the machine too.
    let named: Vec<(String, Option<String>)> = sqlx::query_as("SELECT kind, machine_label FROM audit_events WHERE machine_id = $1 AND kind IN ('machine.online', 'machine.rejected', 'machine.confirmed') ORDER BY id")
        .bind(&rig.machine)
        .fetch_all(&rig.admin)
        .await
        .unwrap();
    let mut expected = vec![("machine.online".to_owned(), Some("Joined laptop".to_owned()))];
    expected.extend(std::iter::repeat_n(("machine.rejected".to_owned(), Some("Joined laptop".to_owned())), wrong_codes));
    expected.push(("machine.confirmed".to_owned(), Some("Joined laptop".to_owned())));
    assert_eq!(named, expected);
    for (kind, secret) in [("machine.link_issued", &ticket), ("machine.confirmed", &code)] {
        let found: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE kind = $1 AND detail::text LIKE '%' || $2 || '%'").bind(kind).bind(secret).fetch_one(&rig.admin).await.unwrap();
        assert_eq!(found, 0, "neither the ticket nor the matching code is recorded");
    }
    drop(sink);
    // The same ticket again from another new key: used, 1008 bad_join_ticket, nothing registered.
    let second = format!("{}-join-second", rig.name);
    let (_sink, mut stream) = gate_socket(&rig, &Key::new(72).gate_hello(&second, 2, rig.hub.now_ms(), Some(&ticket))).await;
    let (code, reason) = browser_close(&mut stream).await;
    assert_eq!(code, 1008);
    assert!(reason.starts_with("bad_join_ticket"), "{reason}");
    assert_eq!(allowlisted(&rig, &second).await, None, "registers nothing");
    // An expired ticket: the clock past its 15 minutes; closed alike.
    let (_, body) = hub_post(&rig, "/api/v0/machines/join", &hub_cookie, b"{}".to_vec()).await;
    let expired = serde_json::from_slice::<Value>(&body).unwrap()["ticket"].as_str().unwrap().to_owned();
    rig.now.fetch_add(machine_join::LIFETIME_MS + 1, Ordering::SeqCst);
    let late = format!("{}-join-expired", rig.name);
    let (_sink, mut stream) = gate_socket(&rig, &Key::new(73).gate_hello(&late, 3, rig.hub.now_ms(), Some(&expired))).await;
    let (code, reason) = browser_close(&mut stream).await;
    assert_eq!(code, 1008);
    assert!(reason.starts_with("bad_join_ticket"), "{reason}");
    assert_eq!(allowlisted(&rig, &late).await, None);
    // A registered key ignores the (used) ticket; a key without one behaves as before.
    let (_sink, mut stream) = gate_socket(&rig, &key.gate_hello(&rig.machine, 4, rig.hub.now_ms(), Some(&ticket))).await;
    text_frame(&mut stream, "welcome").await;
    let plain = format!("{}-join-plain", rig.name);
    let (_sink, mut stream) = gate_socket(&rig, &Key::new(74).gate_hello(&plain, 5, rig.hub.now_ms(), None)).await;
    text_frame(&mut stream, "welcome").await;
    assert_eq!(allowlisted(&rig, &plain).await, None, "a plain hello registers nothing");
    // The first tunnel, replaced by the second hello of its key, is recorded offline with the
    // time it was online.
    let deadline = tokio::time::Instant::now() + WAIT;
    let offline: Value = loop {
        let row: Option<Value> = sqlx::query_scalar("SELECT detail FROM audit_events WHERE kind = 'machine.offline' AND machine_id = $1 ORDER BY id LIMIT 1").bind(&rig.machine).fetch_optional(&rig.admin).await.unwrap();
        if let Some(detail) = row {
            break detail;
        }
        assert!(tokio::time::Instant::now() < deadline, "the offline record within the wait");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(offline["durationMs"].as_u64().is_some() && offline["reason"].is_string(), "{offline}");
    rig.cleanup().await;
}

/// R4 of the 2026-12-04 flow review: a join the account store cannot finish is "try again
/// later", never a refused or spent ticket. A store failure after the ticket's take (a trigger
/// that raises on the allowlist insert of this rig's machine only) closes the gate's socket 1013
/// `store_unavailable` with no frame before it, and rolls the take back with the rest; once the
/// store answers, the same ticket joins.
#[tokio::test]
async fn a_store_failure_during_a_join_is_try_again_and_spends_no_ticket() {
    let Some(rig) = rig("tunnel-join-store", TunnelConfig::default()).await else { return };
    let hub_cookie = rig.cookie().await;
    let (status, body) = hub_post(&rig, "/api/v0/machines/join", &hub_cookie, b"{}".to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let ticket = serde_json::from_slice::<Value>(&body).unwrap()["ticket"].as_str().unwrap().to_owned();
    let failing = format!("drc_test_fail_{}", nanos());
    sqlx::query(&format!("CREATE FUNCTION {failing}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'test: the store fails'; END $$")).execute(&rig.admin).await.unwrap();
    sqlx::query(&format!("CREATE TRIGGER {failing} BEFORE INSERT ON device_allowlist FOR EACH ROW WHEN (NEW.device_id = '{}') EXECUTE FUNCTION {failing}()", rig.machine)).execute(&rig.admin).await.unwrap();
    let key = Key::new(75);
    let (_sink, mut stream) = gate_socket(&rig, &key.gate_hello(&rig.machine, 1, rig.hub.now_ms(), Some(&ticket))).await;
    let close = loop {
        match tokio::time::timeout(WAIT, stream.next()).await.expect("the Hub closes within the wait") {
            Some(Ok(WsMessage::Close(Some(frame)))) => break (u16::from(frame.code), frame.reason.to_string()),
            Some(Ok(WsMessage::Text(text))) => panic!("no frame before the close: {text}"),
            Some(Ok(_)) => {}
            other => panic!("the socket ended without a close frame: {other:?}"),
        }
    };
    let unused: Option<i64> = sqlx::query_scalar("SELECT used_at_ms FROM machine_join_tickets WHERE ticket_hash = $1").bind(sessions::token_hash(&ticket).as_slice()).fetch_one(&rig.admin).await.unwrap();
    let registered = allowlisted(&rig, &rig.machine).await;
    sqlx::query(&format!("DROP TRIGGER {failing} ON device_allowlist")).execute(&rig.admin).await.unwrap();
    sqlx::query(&format!("DROP FUNCTION {failing}()")).execute(&rig.admin).await.unwrap();
    assert_eq!(close, (1013, "store_unavailable".to_owned()), "try again later, not bad_join_ticket");
    assert_eq!((unused, registered), (None, None), "the take was rolled back and nothing is registered");
    // The store answers again: the same ticket joins.
    let (_sink, mut stream) = gate_socket(&rig, &key.gate_hello(&rig.machine, 2, rig.hub.now_ms(), Some(&ticket))).await;
    text_frame(&mut stream, "welcome").await;
    assert!(allowlisted(&rig, &rig.machine).await.is_some(), "registered by the same ticket");
    rig.cleanup().await;
}

/// A hello whose `auth.session` carries an account session is refused before its join ticket
/// is looked at (2026-12-05, a finding of the independent review: the join spent the ticket
/// and the admission refused the hello after it). The ticket stays unspent and nothing is
/// registered; the same key's hello without the session then joins with the same ticket.
#[tokio::test]
async fn a_hello_with_an_account_session_is_refused_before_it_spends_its_join_ticket() {
    let Some(rig) = rig("tunnel-join-session", TunnelConfig::default()).await else { return };
    let hub_cookie = rig.cookie().await;
    let (status, body) = hub_post(&rig, "/api/v0/machines/join", &hub_cookie, b"{}".to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let ticket = serde_json::from_slice::<Value>(&body).unwrap()["ticket"].as_str().unwrap().to_owned();
    let key = Key::new(76);
    let (_sink, mut stream) = gate_socket(&rig, &key.signed_hello(&rig.machine, 1, rig.hub.now_ms(), Some(&ticket), Some(&hub_cookie))).await;
    let refused = match tokio::time::timeout(WAIT, stream.next()).await.expect("the Hub answers within the wait") {
        Some(Ok(WsMessage::Text(text))) => serde_json::from_str::<Value>(text.as_str()).expect("a JSON frame"),
        other => panic!("the refusal frame first: {other:?}"),
    };
    assert_eq!((refused["t"].as_str(), refused["message"].as_str()), (Some("error"), Some(SESSION_HELLO_REFUSED)), "{refused}");
    assert_eq!(browser_close(&mut stream).await, (1008, CLOSE_ADMISSION.to_owned()));
    let used: Option<i64> = sqlx::query_scalar("SELECT used_at_ms FROM machine_join_tickets WHERE ticket_hash = $1").bind(sessions::token_hash(&ticket).as_slice()).fetch_one(&rig.admin).await.unwrap();
    assert_eq!((used, allowlisted(&rig, &rig.machine).await), (None, None), "the ticket is unspent and nothing is registered");
    let (_sink, mut stream) = gate_socket(&rig, &key.gate_hello(&rig.machine, 2, rig.hub.now_ms(), Some(&ticket))).await;
    text_frame(&mut stream, "welcome").await;
    assert!(allowlisted(&rig, &rig.machine).await.is_some(), "the same ticket joins without the session");
    rig.cleanup().await;
}

/// What the command line ends reaches a running Hub (2026-12-05, a finding of the independent
/// review): `account revoke-session` and `account delete` run in a process of their own, whose
/// store no Hub is attached to. They NOTIFY `hub_events` on commit and the Hub's listener, wired
/// as the binary wires it, closes the session's streams and the tunnel of the machine the
/// deletion removed.
#[tokio::test]
async fn the_command_line_s_session_revoke_and_account_delete_reach_the_running_hub() {
    let Some(rig) = rig("tunnel-cli-events", TunnelConfig::default()).await else { return };
    let events_hub = rig.hub.clone();
    tokio::spawn(hub_events::listen(rig.accounts.pool().clone(), move |event| hub_events::apply(&events_hub, event)));
    // The listener is up once its connection ran the LISTEN: a notification before it is lost.
    let listening = async {
        while sqlx::query_scalar::<_, i64>("SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND query LIKE 'LISTEN %hub_events%'").fetch_one(&rig.admin).await.unwrap() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(WAIT, listening).await.expect("the listener is up within the wait");
    let mut gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.grant().await;
    let cookie = rig.machine_cookie(&hub_cookie).await;
    let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    ws.send(WsMessage::text("live")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("live"));
    // The command line's store: the same database, no Hub attached.
    let clock = {
        let now = rig.now.clone();
        Arc::new(move || now.load(Ordering::SeqCst)) as dsh_remote_hub::hub::Clock
    };
    let command_line = Accounts::new(rig.accounts.pool().clone(), PasswordPolicy::TEST, clock).with_secrets(test_key());
    assert!(command_line.revoke_session(&sessions::hex(&sessions::token_hash(&hub_cookie))).await.expect("the revoke"));
    let (code, reason) = browser_close(&mut ws).await;
    assert_eq!(code, 1008);
    assert!(reason.contains("session ended"), "{reason}");
    // The account's own machine goes with it. The shared test database may have made the rig's
    // account its first, and so its only, administrator: unmade, it can be deleted.
    sqlx::query("UPDATE accounts SET is_admin = FALSE WHERE name = $1").bind(&rig.name).execute(&rig.admin).await.unwrap();
    let deleted = command_line.delete(&rig.name).await.expect("the delete");
    assert_eq!(deleted.machines.iter().map(|machine| machine.machine_id.as_str()).collect::<Vec<_>>(), [rig.machine.as_str()]);
    let (code, reason) = gate.closed().await;
    assert_eq!(code, 1008, "{reason}");
    assert!(reason.starts_with("machine_revoked"), "{reason}");
    assert!(rig.hub.tunnels().machine(&rig.machine).is_none(), "the registry forgot it");
    rig.cleanup().await;
}

#[tokio::test]
async fn the_contract_vectors_decode_through_the_hub_s_codec() {
    let vectors = page_tunnel::vectors::load_v0().expect("the vectors load");
    let mut valid = 0;
    for case in vectors.valid() {
        case.verify().expect("a valid vector decodes");
        valid += 1;
    }
    let mut invalid = 0;
    for case in vectors.invalid() {
        case.verify().expect("an invalid vector is refused");
        invalid += 1;
    }
    assert!(valid + invalid >= 40, "{valid} valid and {invalid} invalid cases");
}

/// Mutual revocation from the machine's side (the evening decision of 2026-12-03, C22 of the
/// local simulation): the gate's `revoke-access` ends the account's access - its streams close
/// with `revoked`, the Hub answers `access-revoked`, the next request is 403 `access_revoked`,
/// nothing renews it, and the machine leaves the account's list. A frame for an account
/// without an access changes nothing and the tunnel stays open.
#[tokio::test]
async fn the_gate_s_revoke_access_ends_the_account_s_access_and_the_hub_answers_access_revoked() {
    let Some(rig) = rig("tunnel-revoke-access", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    ws.send(WsMessage::text("live")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("live"));
    let account_id = rig.account_id().await;
    // An account without an access: ignored and logged, the tunnel stays open.
    gate.outbox.send(json!({ "t": "revoke-access", "account": "999999" }).to_string()).await.expect("queued");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(rig.hub.tunnels().machine(&rig.machine).is_some_and(|machine| machine.online));
    assert!(gate.log.texts.lock().unwrap().is_empty(), "no answer for a stranger");
    ws.send(WsMessage::text("still open")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("still open"), "the stream lives");

    gate.outbox.send(json!({ "t": "revoke-access", "account": account_id.to_string() }).to_string()).await.expect("queued");
    let (code, reason) = browser_close(&mut ws).await;
    assert_eq!(code, 1008, "{reason}");
    assert!(reason.contains("revoked"), "{reason}");
    gate.until(|log| log.texts.lock().unwrap().iter().any(|text| text.contains("access-revoked"))).await;
    let told: Vec<Value> = gate.log.texts.lock().unwrap().iter().map(|text| serde_json::from_str(text).expect("JSON")).collect();
    assert_eq!(told, [json!({ "t": "access-revoked", "account": account_id.to_string(), "name": rig.name })]);
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::FORBIDDEN, "access_revoked".to_owned()));
    assert_eq!(machine_grants::lookup(&rig.admin, &rig.machine, account_id, rig.hub.now_ms()).await.unwrap(), machine_grants::Decision::Revoked, "the row stays as a tombstone");
    assert!(rig.hub.tunnels().machine(&rig.machine).is_some_and(|machine| machine.online), "the machine itself stays");
    // Nothing renews a revoked pair, and the machine left the account's list.
    let hub_cookie = rig.cookie().await;
    rig.proved(&hub_cookie).await;
    let (status, body) = hub_post(&rig, &format!("/api/v0/machines/{}/renew", rig.machine), &hub_cookie, br#"{"days":30}"#.to_vec()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "access_revoked".to_owned()), "{}", String::from_utf8_lossy(&body));
    let (status, listed) = rig.hub_get("/api/v0/machines", &hub_cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["machines"].as_array().expect("a list").len(), 0, "{listed}");
    rig.cleanup().await;
}

/// The web route gives up the account's own access (C21 of the local simulation): 204, the
/// streams close with `revoked`, the gate is told `access-revoked`, the next request is 403
/// `access_revoked`; without a fresh proof nothing happens.
#[tokio::test]
async fn the_grant_revoke_route_gives_up_the_account_s_own_access_and_tells_the_gate() {
    let Some(rig) = rig("tunnel-grant-revoke", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut ws, status) = browser_ws(&rig, "/ws", &cookie).await;
    assert_eq!(status, 101);
    let hub_cookie = rig.cookie().await;
    let path = format!("/api/v0/machines/{}/grant/revoke", rig.machine);
    let (status, body) = hub_post(&rig, &path, &hub_cookie, b"{}".to_vec()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()), "a fresh proof first");
    ws.send(WsMessage::text("nothing happened")).await.expect("sent");
    assert_eq!(next_message(&mut ws).await, WsMessage::text("nothing happened"), "nothing closed");
    rig.proved(&hub_cookie).await;
    let (status, body) = hub_post(&rig, &path, &hub_cookie, b"{}".to_vec()).await;
    assert_eq!((status, body.len()), (StatusCode::NO_CONTENT, 0), "{}", String::from_utf8_lossy(&body));
    let (code, reason) = browser_close(&mut ws).await;
    assert_eq!(code, 1008, "{reason}");
    gate.until(|log| log.texts.lock().unwrap().iter().any(|text| text.contains("access-revoked"))).await;
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::FORBIDDEN, "access_revoked".to_owned()));
    // Again: no live access, 404.
    rig.proved(&hub_cookie).await;
    let (status, body) = hub_post(&rig, &path, &hub_cookie, b"{}".to_vec()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::NOT_FOUND, "machine_not_found".to_owned()));
    rig.cleanup().await;
}

/// The Hub throws the machine out (C23 of the local simulation): its key leaves the allowlist,
/// every access to it is deleted, the next request is a plain refusal, and its tunnel closes
/// 1008 `machine_revoked`.
#[tokio::test]
async fn revoking_the_machine_removes_it_everywhere_and_closes_its_tunnel_with_machine_revoked() {
    let Some(rig) = rig("tunnel-machine-revoke", TunnelConfig::default()).await else { return };
    let mut gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let hub_cookie = rig.cookie().await;
    let path = format!("/api/v0/machines/{}/revoke", rig.machine);
    let (status, body) = hub_post(&rig, &path, &hub_cookie, b"{}".to_vec()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::FORBIDDEN, "proof_required".to_owned()));
    rig.proved(&hub_cookie).await;
    let (status, body) = hub_post(&rig, &path, &hub_cookie, b"{}".to_vec()).await;
    assert_eq!((status, body.len()), (StatusCode::NO_CONTENT, 0), "{}", String::from_utf8_lossy(&body));
    let (code, reason) = gate.closed().await;
    assert_eq!(code, 1008, "{reason}");
    assert!(reason.starts_with("machine_revoked"), "{reason}");
    assert_eq!(allowlisted(&rig, &rig.machine).await, None, "the key is gone");
    assert_eq!(machine_grants::lookup(&rig.admin, &rig.machine, rig.account_id().await, rig.hub.now_ms()).await.unwrap(), machine_grants::Decision::None, "no access rows");
    assert!(rig.hub.tunnels().machine(&rig.machine).is_none(), "the registry forgot it");
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "the machine is gone: its cookie is nobody's, as a stranger's");
    let (status, listed) = rig.hub_get("/api/v0/machines", &hub_cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["machines"].as_array().expect("a list").len(), 0, "{listed}");
    rig.cleanup().await;
}

/// The gate's `machine-leave` (J2 of the local simulation): the machine is removed, its tunnel
/// closes 1008 `machine_left`, and its cookie is nobody's.
#[tokio::test]
async fn the_gate_s_machine_leave_removes_it_and_closes_the_tunnel_with_machine_left() {
    let Some(rig) = rig("tunnel-machine-leave", TunnelConfig::default()).await else { return };
    let mut gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    gate.outbox.send(json!({ "t": "machine-leave" }).to_string()).await.expect("queued");
    let (code, reason) = gate.closed().await;
    assert_eq!(code, 1008, "{reason}");
    assert!(reason.starts_with("machine_left"), "{reason}");
    assert_eq!(allowlisted(&rig, &rig.machine).await, None);
    assert_eq!(machine_grants::lookup(&rig.admin, &rig.machine, rig.account_id().await, rig.hub.now_ms()).await.unwrap(), machine_grants::Decision::None);
    assert!(rig.hub.tunnels().machine(&rig.machine).is_none());
    assert_eq!(rig.refusal("/", Some(&cookie)).await, (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "its cookie is nobody's");
    rig.cleanup().await;
}

/// Routing by path (the final plan of 2026-12-03; R4 and R5 of the local simulation): the bare
/// machine path is 308 to the page root, and nothing under `/m/<id>/` is the Hub's own - the
/// `..`, `%2e%2e` and `/api/v0/` forms reach the machine as the paths they are.
#[tokio::test]
async fn the_bare_machine_path_redirects_and_path_tricks_reach_the_machine_as_paths() {
    let Some(rig) = rig("tunnel-path-tricks", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let hub_cookie = rig.cookie().await;
    rig.grant().await;
    // A stranger on what looks like the Hub's API under /m/ is refused by the machine page.
    let (status, _, body) = rig.page_raw(&format!("/m/{}/api/v0/whoami", rig.machine), None).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()), "the machine's page, not the Hub's API");
    let (status, _, _) = rig.page_raw(&format!("/m/{}", rig.machine), None).await;
    assert_eq!(status, StatusCode::PERMANENT_REDIRECT);
    let cookie = rig.machine_cookie(&hub_cookie).await;
    for (sent, forwarded) in [("/../api/v0/whoami", "/../api/v0/whoami"), ("/%2e%2e/api/v0/whoami", "/%2e%2e/api/v0/whoami"), ("/api/v0/login", "/api/v0/login"), ("/healthz", "/healthz"), ("/tunnel", "/tunnel")] {
        let (status, _, _) = rig.page_raw(&format!("/m/{}{sent}", rig.machine), Some(&cookie)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{sent}: the fake DSH answers for its own paths");
        gate.until(|log| log.opens.lock().unwrap().iter().any(|(_, request)| request.path == forwarded)).await;
    }
    let (status, headers, _) = rig.page_raw(&format!("/m/{}?a=1", rig.machine), Some(&cookie)).await;
    assert_eq!(status, StatusCode::PERMANENT_REDIRECT);
    assert_eq!(headers.get(header::LOCATION).unwrap(), format!("/m/{}/?a=1", rig.machine).as_str(), "the query survives the redirect");
    // The Hub's own /api/v0/whoami outside /m/ is the Hub's.
    let (status, _) = rig.hub_get("/api/v0/whoami", &hub_cookie).await;
    assert_eq!(status, StatusCode::OK);
    rig.cleanup().await;
}

/// A plugin of the machine's page that counts its paths from the root asks for them at the Hub's
/// root (the owner's report of 2026-12-04): the Hub had a 404 for a path with a file name, and
/// its own page for an address-bar route. The request comes from the open page, which its
/// `Referer` names: the Hub sends it back under the machine with a 307, and the browser asks
/// again there with the machine cookie, as for any request of that page, so the relay's own
/// checks apply unchanged. The Hub's files, its root page and its API stay the Hub's; without the
/// page's address the Hub answers as before. The page's address is under the Hub's public origin,
/// whatever `Host` the request carries. A navigation is never sent back: the machine list a
/// refused navigation lands on stays the Hub's even when the navigation left a machine's page.
#[tokio::test]
async fn a_root_absolute_request_of_an_open_page_is_sent_under_its_machine() {
    let Some(rig) = rig("tunnel-page-fallback", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    // The page's address under the public origin; the requests reach the listener with its own Host.
    let page_address = format!("{ORIGIN}/m/{}/", rig.machine);
    let from_page = [("referer", page_address.clone())];
    let location = |headers: &HeaderMap| headers.get(header::LOCATION).and_then(|value| value.to_str().ok()).map(str::to_owned);
    // The reads the page could not make (a path with a file name: 404; an address-bar route: the
    // web app's page): 307 to the same path and query under the machine, kept by no cache.
    for path in ["/api/dsh-remote-computer/status?x=1", "/chunks"] {
        let (status, headers, body) = rig.page_from(PEER, "GET", &format!("__raw__{path}"), None, &from_page, Vec::new()).await;
        assert_eq!(status, StatusCode::TEMPORARY_REDIRECT, "{path}: {}", String::from_utf8_lossy(&body));
        assert_eq!(location(&headers).as_deref(), Some(rig.page_path(path).as_str()), "{path}");
        assert_eq!(headers.get(header::CACHE_CONTROL).and_then(|value| value.to_str().ok()), Some("no-store"), "{path}");
    }
    // The browser follows with the machine cookie: the machine answers, as for the page's own requests.
    let (status, _, body) = rig.page("GET", "/chunks", Some(&cookie), &[], Vec::new()).await;
    assert_eq!((status, body), (StatusCode::OK, Bytes::from_static(b"first<second>third")));
    // A write goes the same way, as a 307: the method and the body stay the browser's to send again.
    let (status, headers, _) = rig.page_from(PEER, "POST", "__raw__/echo", None, &from_page, b"x".to_vec()).await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(location(&headers).as_deref(), Some(rig.page_path("echo").as_str()));
    let (status, headers, body) = rig.page("POST", "/echo", Some(&cookie), &[], b"x".to_vec()).await;
    assert_eq!((status, headers["x-saw-method"].to_str().unwrap_or_default(), body), (StatusCode::OK, "POST", Bytes::from_static(b"x")));
    // Without the page's address the Hub answers as before: its page for an address-bar route, the
    // 404 of a file it has not, the web app's 405 for a write.
    let (status, _, _) = rig.page_from(PEER, "GET", "__raw__/chunks", None, &[], Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "no Referer: the web app's page");
    let (status, _, _) = rig.page_from(PEER, "GET", "__raw__/api/dsh-remote-computer/status", None, &[], Vec::new()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no Referer: the 404");
    let (status, _, body) = rig.page_from(PEER, "POST", "__raw__/echo", None, &[], b"x".to_vec()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed".to_owned()), "no Referer: the 405");
    // Another server's page, a page of this Hub that is no machine's, or a machine's page under an
    // address that is not the public origin (the listener's own, the other scheme) names no machine.
    for referer in [
        "http://evil.example/m/x/".to_owned(),
        format!("{ORIGIN}/machines"),
        format!("{ORIGIN}/m/"),
        format!("http://{}/m/{}/", rig.host(), rig.machine),
        format!("{}/m/{}/", ORIGIN.replacen("http://", "https://", 1), rig.machine),
    ] {
        for (method, path, expected) in [("GET", "/api/dsh-remote-computer/status", StatusCode::NOT_FOUND), ("GET", "/chunks", StatusCode::OK), ("POST", "/echo", StatusCode::METHOD_NOT_ALLOWED)] {
            let (status, _, _) = rig.page_from(PEER, method, &format!("__raw__{path}"), None, &[("referer", referer.clone())], b"x".to_vec()).await;
            assert_eq!(status, expected, "Referer {referer}: {method} {path}");
        }
    }
    // A path that would not keep its meaning under the prefix is left to the Hub's answer.
    for path in ["/api/x/../y", "/api/x//y", "/api/x/./y"] {
        let (status, _, _) = rig.page_from(PEER, "GET", &format!("__raw__{path}"), None, &from_page, Vec::new()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    // What the Hub does have stays the Hub's: its root page, its files and its API.
    let (status, _, _) = rig.page_from(PEER, "GET", "__raw__/", None, &from_page, Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "the Hub's root page");
    let (status, _, _) = rig.page_from(PEER, "GET", "__raw__/index.html", None, &from_page, Vec::new()).await;
    assert_eq!(status, StatusCode::OK, "a file of the web app");
    let (status, _, body) = rig.page_from(PEER, "GET", "__raw__/api/v0/whoami", None, &from_page, Vec::new()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "bad_credentials".to_owned()), "the Hub's API answers for itself");
    // The redirect decides nothing about who reaches the machine.
    let (status, _, body) = rig.page("POST", "/echo", None, &[], b"x".to_vec()).await;
    assert_eq!((status, error_of(&body)), (StatusCode::UNAUTHORIZED, "unauthenticated".to_owned()));
    // A navigation from the page keeps the Hub's answer, by fetch metadata or by an Accept that
    // names HTML: the web app's page for an address-bar route, the 404 of a file it has not.
    let navigate = |mode: &str| -> [(&'static str, String); 2] {
        if mode == "metadata" {
            [("referer", page_address.clone()), ("sec-fetch-mode", "navigate".to_owned())]
        } else {
            [("referer", page_address.clone()), ("accept", "text/html,application/xhtml+xml".to_owned())]
        }
    };
    for mode in ["metadata", "accept"] {
        let (status, headers, _) = rig.page_from(PEER, "GET", "__raw__/chunks", None, &navigate(mode), Vec::new()).await;
        assert_eq!((status, headers.get(header::LOCATION).is_none()), (StatusCode::OK, true), "{mode}: a navigation gets the web app's page");
        let (status, _, _) = rig.page_from(PEER, "GET", "__raw__/api/dsh-remote-computer/status", None, &navigate(mode), Vec::new()).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{mode}: a navigation gets the Hub's 404");
    }
    // A navigation the Hub refuses lands on the machine list, and the browser follows that 303
    // with the Referer of the page the navigation left: the list stays the Hub's page. Sent
    // under the page's machine, it would have shown that machine's page in place of the reason
    // (a navigation to another machine), or gone round once more (to the same one).
    let (status, headers, _) = rig.page_from(PEER, "GET", "/", None, &navigate("metadata"), Vec::new()).await;
    let list = format!("/machines?machine={}&reason=unauthenticated", rig.machine);
    assert_eq!((status, headers.get(header::LOCATION).and_then(|value| value.to_str().ok())), (StatusCode::SEE_OTHER, Some(list.as_str())), "the refused navigation goes to the list");
    let (status, headers, body) = rig.page_from(PEER, "GET", &format!("__raw__{list}"), None, &navigate("metadata"), Vec::new()).await;
    assert_eq!((status, headers.get(header::LOCATION).is_none()), (StatusCode::OK, true), "the list is the Hub's page: {}", String::from_utf8_lossy(&body));
    assert!(String::from_utf8_lossy(&body).contains("<html"), "the web app's page");
    rig.cleanup().await;
}
// ---- The browser hop's permessage-deflate (the record of 2026-12-07) ----

/// The RFC 6455 section 1.3 example key and its accept: the raw browser's handshake is
/// checked against the standard's own vector, not the Hub's computation.
const RAW_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const RAW_ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";
const RAW_MASK: [u8; 4] = [0x12, 0x34, 0x56, 0x78];

/// A raw-TCP browser WebSocket speaking permessage-deflate independently of the Hub's codec:
/// the handshake is written by hand, client frames are masked with a fixed key, and text
/// compresses with flate2 as RFC 7692 spells it. The Hub's own codec is never used here, so
/// one shared bug cannot pass both sides.
struct RawBrowser {
    socket: tokio::net::TcpStream,
    buf: Vec<u8>,
    deflate: bool,
}

impl RawBrowser {
    async fn open(rig: &Rig, path: &str, cookie: &str, offer_deflate: bool) -> (RawBrowser, u16, HeaderMap) {
        Self::open_offer(rig, path, cookie, offer_deflate.then_some("permessage-deflate; client_max_window_bits")).await
    }

    /// `open` with the exact `sec-websocket-extensions` offer (None offers no extension).
    async fn open_offer(rig: &Rig, path: &str, cookie: &str, extensions: Option<&str>) -> (RawBrowser, u16, HeaderMap) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut socket = tokio::net::TcpStream::connect(rig.addr).await.expect("the Hub's listener");
        let mut request = format!(
            "GET {} HTTP/1.1\r\nhost: {}\r\ncookie: {}={}\r\norigin: {}\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-key: {}\r\nsec-websocket-version: 13\r\n",
            rig.page_path(path), rig.host(), MACHINE_COOKIE_NAME, cookie, ORIGIN, RAW_KEY
        );
        if let Some(extensions) = extensions {
            request.push_str(&format!("sec-websocket-extensions: {extensions}\r\n"));
        }
        request.push_str("\r\n");
        socket.write_all(request.as_bytes()).await.expect("the handshake writes");
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            let read = tokio::time::timeout(WAIT, socket.read(&mut chunk)).await.expect("the answer within the wait").expect("the socket reads");
            assert!(read > 0, "the Hub answers the handshake");
            buf.extend_from_slice(&chunk[..read]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break pos + 4; }
        };
        let head = String::from_utf8(buf[..head_end].to_vec()).expect("the head is text");
        let mut lines = head.split("\r\n");
        let status: u16 = lines.next().expect("a status line").split(' ').nth(1).expect("a status code").parse().expect("a number");
        let mut headers = HeaderMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(HeaderName::from_bytes(name.trim().as_bytes()).expect("a header name"), value.trim().parse().expect("a header value"));
            }
        }
        let deflate = headers.contains_key("sec-websocket-extensions");
        (RawBrowser { socket, buf: buf[head_end..].to_vec(), deflate }, status, headers)
    }

    async fn fill(&mut self, need: usize) {
        use tokio::io::AsyncReadExt;
        let mut chunk = [0u8; 16 * 1024];
        while self.buf.len() < need {
            let read = tokio::time::timeout(WAIT, self.socket.read(&mut chunk)).await.expect("a frame within the wait").expect("the socket reads");
            assert!(read > 0, "the Hub keeps the socket open");
            self.buf.extend_from_slice(&chunk[..read]);
        }
    }

    /// One server frame: fin, rsv1, opcode, payload (server frames are never masked).
    async fn frame(&mut self) -> (bool, bool, u8, Vec<u8>) {
        self.fill(2).await;
        let b0 = self.buf[0];
        let b1 = self.buf[1];
        assert_eq!(b1 & 0x80, 0, "a server frame is never masked");
        let len7 = (b1 & 0x7f) as usize;
        let (len, header) = match len7 {
            126 => { self.fill(4).await; (u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize, 4) }
            127 => { self.fill(10).await; (u64::from_be_bytes(self.buf[2..10].try_into().expect("eight bytes")) as usize, 10) }
            n => (n, 2),
        };
        self.fill(header + len).await;
        let payload = self.buf[header..header + len].to_vec();
        self.buf.drain(..header + len);
        (b0 & 0x80 != 0, b0 & 0x40 != 0, b0 & 0x0f, payload)
    }

    /// One whole message: fragments joined, an RSV1 payload inflated. A close comes back as
    /// opcode 8 with its raw payload.
    async fn message(&mut self) -> (u8, bool, Vec<u8>) {
        let mut data = Vec::new();
        let mut first: Option<(u8, bool)> = None;
        loop {
            let (fin, rsv1, opcode, payload) = self.frame().await;
            match opcode {
                0x1 | 0x2 => { assert!(first.is_none(), "a new message mid-fragment"); first = Some((opcode, rsv1)); data.extend_from_slice(&payload); }
                0x0 => { assert!(first.is_some(), "a continuation with no message"); data.extend_from_slice(&payload); }
                0x8 => return (0x8, false, payload),
                0x9 | 0xA => continue,
                other => panic!("an unexpected opcode {other}"),
            }
            if fin { break; }
        }
        let (opcode, rsv1) = first.expect("a message");
        if rsv1 { (opcode, true, raw_inflate(&data)) } else { (opcode, false, data) }
    }

    /// A masked client frame; `mask` None sends it unmasked (a fault the Hub must refuse).
    async fn send(&mut self, fin: bool, rsv1: bool, opcode: u8, payload: &[u8], mask: Option<[u8; 4]>) {
        use tokio::io::AsyncWriteExt;
        let mut frame = Vec::with_capacity(14 + payload.len());
        frame.push((if fin { 0x80 } else { 0 }) | (if rsv1 { 0x40 } else { 0 }) | opcode);
        let mask_bit = if mask.is_some() { 0x80 } else { 0 };
        let len = payload.len();
        if len < 126 { frame.push(mask_bit | len as u8); }
        else if len <= 0xffff { frame.push(mask_bit | 126); frame.extend_from_slice(&(len as u16).to_be_bytes()); }
        else { frame.push(mask_bit | 127); frame.extend_from_slice(&(len as u64).to_be_bytes()); }
        if let Some(mask) = mask {
            frame.extend_from_slice(&mask);
            for (index, byte) in payload.iter().enumerate() { frame.push(byte ^ mask[index % 4]); }
        } else { frame.extend_from_slice(payload); }
        self.socket.write_all(&frame).await.expect("the frame writes");
    }

    /// A text message as a browser sends it: compressed when agreed and at least 1 KiB.
    async fn send_text(&mut self, text: &str) {
        let compress = self.deflate && text.len() >= 1024;
        let payload = if compress { raw_deflate(text.as_bytes()) } else { text.as_bytes().to_vec() };
        self.send(true, compress, 0x1, &payload, Some(RAW_MASK)).await;
    }

    async fn send_close(&mut self, code: u16, reason: &str) {
        let mut payload = code.to_be_bytes().to_vec();
        payload.extend_from_slice(reason.as_bytes());
        self.send(true, false, 0x8, &payload, Some(RAW_MASK)).await;
    }
}

/// RFC 7692 compression as an independent implementation spells it (flate2, level 1, the
/// sync marker removed).
fn raw_deflate(payload: &[u8]) -> Vec<u8> {
    let mut compressor = Compress::new(Compression::new(1), false);
    let mut out: Vec<u8> = Vec::new();
    loop {
        out.reserve((payload.len() - compressor.total_in() as usize).max(64) + 64);
        compressor.compress_vec(&payload[compressor.total_in() as usize..], &mut out, FlushCompress::Sync).expect("compresses");
        if compressor.total_in() as usize >= payload.len() && out.ends_with(&[0, 0, 0xff, 0xff]) {
            break;
        }
    }
    out.truncate(out.len() - 4);
    out
}

/// RFC 7692 inflation: the sync marker appended back, raw inflate until the input is consumed.
fn raw_inflate(payload: &[u8]) -> Vec<u8> {
    let mut data = payload.to_vec();
    data.extend_from_slice(&[0, 0, 0xff, 0xff]);
    let mut decompressor = Decompress::new(false);
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut pos = 0;
    loop {
        let before_in = decompressor.total_in();
        let before_out = decompressor.total_out();
        decompressor.decompress(&data[pos..], &mut chunk, FlushDecompress::Sync).expect("inflates");
        out.extend_from_slice(&chunk[..(decompressor.total_out() - before_out) as usize]);
        pos += (decompressor.total_in() - before_in) as usize;
        if pos >= data.len() { break; }
    }
    out
}

/// The record of 2026-12-07: the Hub agrees permessage-deflate with the browser, the greeting
/// travels compressed (RSV1, smaller on the wire than the text), binary and small text stay
/// uncompressed, the browser's own compressed message is inflated and echoed compressed, and
/// the close is echoed with its code.
#[tokio::test]
async fn the_browser_hop_compresses_the_greeting_and_echoes_both_ways() {
    let Some(rig) = rig("tunnel-ws-deflate", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut browser, status, answer) = RawBrowser::open(&rig, "/api/remote.mux?greeting=ascii", &cookie, true).await;
    assert_eq!(status, 101);
    assert_eq!(answer.get("sec-websocket-accept").and_then(|v| v.to_str().ok()), Some(RAW_ACCEPT), "the RFC 6455 accept of the example key");
    let extensions = answer.get("sec-websocket-extensions").and_then(|v| v.to_str().ok()).expect("the extension is agreed");
    assert!(extensions.contains("permessage-deflate") && extensions.contains("server_no_context_takeover") && extensions.contains("client_no_context_takeover"), "{extensions}");
    assert!(browser.deflate);

    // The greeting on the wire: ONE frame, RSV1 set, the payload smaller than the text.
    let (fin, rsv1, opcode, payload) = browser.frame().await;
    assert_eq!((fin, rsv1, opcode), (true, true, 0x1), "the compressed greeting is one text frame with RSV1");
    assert!(payload.len() < GREETING_LEN, "the wire payload {} is smaller than the greeting {}", payload.len(), GREETING_LEN);
    assert_eq!(String::from_utf8(raw_inflate(&payload)).expect("utf8"), ascii_greeting());
    // The binary greeting: never compressed.
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1), (0x2, false), "binary stays as it is");
    assert_eq!(bytes, ascii_greeting().into_bytes());

    // Small text both ways stays uncompressed (the 1 KiB threshold).
    browser.send_text("ping from the browser").await;
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1, String::from_utf8(bytes).expect("utf8")), (0x1, false, "ping from the browser".to_owned()));

    // A large browser message compresses on the way in; the Hub inflates it, DSH echoes it,
    // and the Hub compresses the echo again.
    let large = "The quick brown fox jumps over the lazy dog. ".repeat(200);
    browser.send_text(&large).await;
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1), (0x1, true), "the large echo compresses");
    assert_eq!(String::from_utf8(bytes).expect("utf8"), large);

    // The browser closes; the Hub echoes the code and the gate learns the browser is gone.
    browser.send_close(1000, "bye").await;
    let (opcode, _, payload) = browser.message().await;
    assert_eq!(opcode, 0x8, "a close answers the close");
    assert_eq!(u16::from_be_bytes([payload[0], payload[1]]), 1000);
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.message.contains("browser-closed"))).await;
    rig.cleanup().await;
}

/// The pieces of the contract of 2026-12-07 join BEFORE the browser hop compresses: the
/// multi-byte greeting arrives as one compressed text message, whole.
#[tokio::test]
async fn pieces_join_before_the_browser_hop_compresses() {
    let Some(rig) = rig("tunnel-ws-deflate-pieces", piece_tunnel()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut browser, status, _) = RawBrowser::open(&rig, "/api/remote.mux?greeting=utf8", &cookie, true).await;
    assert_eq!(status, 101);
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1), (0x1, true), "one compressed text message");
    assert_eq!(String::from_utf8(bytes).expect("utf8"), utf8_greeting());
    gate.until(|log| log.pieces.lock().unwrap().len() >= 4).await;
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1), (0x2, false), "the binary greeting uncompressed");
    assert_eq!(bytes.len(), GREETING_LEN);
    browser.send_close(1000, "").await;
    rig.cleanup().await;
}

/// A browser fault is a close with its code, never a panic: an unmasked frame and an orphan
/// continuation are 1002, a compressed message inflating past the cap is 1009.
#[tokio::test]
async fn a_browser_fault_closes_the_socket_with_its_code() {
    let Some(rig) = rig("tunnel-ws-deflate-faults", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;

    let (mut browser, status, _) = RawBrowser::open(&rig, "/ws", &cookie, false).await;
    assert_eq!(status, 101);
    browser.send(true, false, 0x1, b"unmasked", None).await;
    let (opcode, _, payload) = browser.message().await;
    assert_eq!((opcode, u16::from_be_bytes([payload[0], payload[1]])), (0x8, 1002), "an unmasked client frame");

    let (mut browser, _, _) = RawBrowser::open(&rig, "/ws", &cookie, false).await;
    browser.send(true, false, 0x0, b"orphan", Some(RAW_MASK)).await;
    let (opcode, _, payload) = browser.message().await;
    assert_eq!((opcode, u16::from_be_bytes([payload[0], payload[1]])), (0x8, 1002), "a continuation with no message");

    let (mut browser, _, answer) = RawBrowser::open(&rig, "/api/remote.mux", &cookie, true).await;
    assert!(answer.contains_key("sec-websocket-extensions"));
    let bomb = raw_deflate(&vec![b'a'; 2 << 20]);
    assert!(bomb.len() < 100_000, "a small frame inflating past the cap");
    browser.send(true, true, 0x1, &bomb, Some(RAW_MASK)).await;
    let (opcode, _, payload) = browser.message().await;
    assert_eq!((opcode, u16::from_be_bytes([payload[0], payload[1]])), (0x8, 1009), "the inflated cap");

    gate.until(|log| log.closes.lock().unwrap().iter().filter(|(_, reason)| reason.message.contains("browser-protocol")).count() >= 3).await;
    rig.cleanup().await;
}
/// RFC 7692 section 7.1.2.2 (the review of 2026-12-07): the simplest offer,
/// `permessage-deflate` without `client_max_window_bits`, must be answered without that
/// parameter — a client receiving it in the response MUST fail the connection. Browsers
/// always send the parameter, so this bare-offer client is the one that exercises the rule.
#[tokio::test]
async fn a_bare_deflate_offer_is_answered_without_client_max_window_bits() {
    let Some(rig) = rig("tunnel-ws-deflate-bare", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut browser, status, answer) = RawBrowser::open_offer(&rig, "/api/remote.mux?greeting=ascii", &cookie, Some("permessage-deflate")).await;
    assert_eq!(status, 101);
    let extensions = answer.get("sec-websocket-extensions").and_then(|v| v.to_str().ok()).expect("the extension is agreed");
    assert!(extensions.contains("permessage-deflate"), "{extensions}");
    assert!(!extensions.contains("client_max_window_bits"), "the response must not carry it unoffered: {extensions}");
    assert!(extensions.contains("server_max_window_bits=15"), "the server window may be carried: {extensions}");
    assert!(browser.deflate);
    // The socket works: the greeting arrives compressed and inflates to the exact text.
    let (fin, rsv1, opcode, payload) = browser.frame().await;
    assert_eq!((fin, rsv1, opcode), (true, true, 0x1));
    assert_eq!(String::from_utf8(raw_inflate(&payload)).expect("utf8"), ascii_greeting());
    // The fake DSH sends the greeting again as binary (uncompressed); consume it.
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1), (0x2, false));
    assert_eq!(bytes, ascii_greeting().into_bytes());
    browser.send_text("small").await;
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1, String::from_utf8(bytes).expect("utf8")), (0x1, false, "small".to_owned()));
    browser.send_close(1000, "").await;
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.message.contains("browser-closed"))).await;
    rig.cleanup().await;
}

/// The design of 2026-12-07: compression is the session channel's alone. The mux path with a
/// query string still compresses — the query is stripped before the exact path match.
#[tokio::test]
async fn the_mux_channel_with_a_query_string_compresses() {
    let Some(rig) = rig("tunnel-ws-mux-query", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut browser, status, answer) = RawBrowser::open(&rig, "/api/remote.mux?greeting=ascii&token=abc&session=42", &cookie, true).await;
    assert_eq!(status, 101);
    assert!(answer.contains_key("sec-websocket-extensions"), "the mux channel agrees the extension despite the query");
    assert!(browser.deflate);
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1), (0x1, true), "the greeting compresses");
    assert_eq!(String::from_utf8(bytes).expect("utf8"), ascii_greeting());
    browser.send_close(1000, "").await;
    rig.cleanup().await;
}

/// A browser that offers no extension on the mux channel gets a plain socket: the greeting
/// travels uncompressed (RSV1 clear) and no extension header is agreed.
#[tokio::test]
async fn the_mux_channel_without_an_offer_stays_plain() {
    let Some(rig) = rig("tunnel-ws-mux-plain", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut browser, status, answer) = RawBrowser::open(&rig, "/api/remote.mux?greeting=ascii", &cookie, false).await;
    assert_eq!(status, 101);
    assert!(!answer.contains_key("sec-websocket-extensions"), "no offer, no extension");
    assert!(!browser.deflate);
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1), (0x1, false), "the greeting is plain text");
    assert_eq!(String::from_utf8(bytes).expect("utf8"), ascii_greeting());
    browser.send_close(1000, "").await;
    rig.cleanup().await;
}

/// An ordinary relayed WebSocket (not the mux channel) never compresses, even when the browser
/// offers permessage-deflate: no extension is agreed and the greeting is plain.
#[tokio::test]
async fn an_ordinary_websocket_path_does_not_compress() {
    let Some(rig) = rig("tunnel-ws-ordinary", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut browser, status, answer) = RawBrowser::open(&rig, "/ws-big", &cookie, true).await;
    assert_eq!(status, 101);
    assert!(!answer.contains_key("sec-websocket-extensions"), "a non-mux path agrees no extension: {answer:?}");
    assert!(!browser.deflate);
    let (opcode, rsv1, bytes) = browser.message().await;
    assert_eq!((opcode, rsv1), (0x1, false), "the greeting is plain text on a non-mux path");
    assert_eq!(String::from_utf8(bytes).expect("utf8"), ascii_greeting());
    browser.send_close(1000, "").await;
    rig.cleanup().await;
}

/// RFC 6455 section 5.2: the most significant bit of a 64-bit payload length MUST be 0;
/// a frame with it set is a protocol fault (1002), not a size fault.
#[tokio::test]
async fn a_frame_length_with_the_high_bit_set_is_a_protocol_fault() {
    use tokio::io::AsyncWriteExt;
    let Some(rig) = rig("tunnel-ws-len-highbit", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut browser, status, _) = RawBrowser::open(&rig, "/ws", &cookie, false).await;
    assert_eq!(status, 101);
    // FIN+text, masked, 64-bit length with the high bit set (2^63), then the mask key.
    browser.socket.write_all(&[0x81, 0xFF, 0x80, 0, 0, 0, 0, 0, 0, 0, 0x12, 0x34, 0x56, 0x78]).await.expect("the frame writes");
    let (opcode, _, payload) = browser.message().await;
    assert_eq!((opcode, u16::from_be_bytes([payload[0], payload[1]])), (0x8, 1002), "the high bit is a protocol fault");
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, reason)| reason.message.contains("browser-protocol"))).await;
    rig.cleanup().await;
}
/// The traffic design of 2026-12-07: a relayed exchange increments the account × machine
/// counters — browser wire and original bytes both ways, and the tunnel payload bytes.
#[tokio::test]
async fn traffic_counters_record_a_relayed_exchange() {
    let Some(rig) = rig("tunnel-traffic", TunnelConfig::default()).await else { return };
    let gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.signed_in().await;
    let (mut browser, status, _) = RawBrowser::open(&rig, "/api/remote.mux?greeting=ascii", &cookie, true).await;
    assert_eq!(status, 101);
    // The greeting arrives as compressed text then uncompressed binary.
    let (_, _, _, payload) = browser.frame().await;
    let _ = raw_inflate(&payload);
    let (_, _, bytes) = browser.message().await;
    assert_eq!(bytes.len(), GREETING_LEN);
    // A small browser message is echoed.
    browser.send_text("traffic probe").await;
    let (_, _, echo) = browser.message().await;
    assert_eq!(String::from_utf8(echo).expect("utf8"), "traffic probe");
    browser.send_close(1000, "").await;
    gate.until(|log| log.closes.lock().unwrap().iter().any(|(_, r)| r.message.contains("browser-closed"))).await;
    // values: wire in/out, original in/out, tunnel in/out.
    let rows = rig.hub.tunnels().traffic().snapshot();
    let row = rows.iter().find(|r| r.machine_id == rig.machine).expect("a row for the machine");
    assert!(row.values[1] > GREETING_LEN as u64, "browser wire out: {:?}", row.values);
    assert!(row.values[3] >= (GREETING_LEN * 2) as u64, "browser original out: {:?}", row.values);
    assert!(row.values[0] > 0, "browser wire in: {:?}", row.values);
    assert!(row.values[2] >= "traffic probe".len() as u64, "browser original in: {:?}", row.values);
    assert!(row.values[4] >= (GREETING_LEN * 2) as u64, "tunnel in: {:?}", row.values);
    assert!(row.values[5] >= "traffic probe".len() as u64, "tunnel out: {:?}", row.values);
    rig.cleanup().await;
}

/// The traffic design of 2026-12-07: counter deltas persist to the traffic table (each flush adds
/// to the stored totals) and seed a fresh registry on reload, so totals continue across a restart.
#[tokio::test]
async fn traffic_totals_persist_and_seed_across_a_reload() {
    let Some(rig) = rig("tunnel-traffic-db", TunnelConfig::default()).await else { return };
    let account = rig.account_id().await;
    let traffic = rig.hub.tunnels().traffic();
    traffic.entry(account, &rig.machine).browser_wire_out.fetch_add(100, Ordering::Relaxed);
    traffic.entry(account, &rig.machine).tunnel_in.fetch_add(40, Ordering::Relaxed);
    traffic_store::upsert_deltas(&rig.admin, &traffic.drain_deltas(), 1000).await.expect("the deltas persist");
    // A second flush adds to the stored totals rather than replacing them.
    traffic.entry(account, &rig.machine).browser_wire_out.fetch_add(5, Ordering::Relaxed);
    traffic_store::upsert_deltas(&rig.admin, &traffic.drain_deltas(), 2000).await.expect("the second deltas persist");
    let rows = traffic_store::load_all(&rig.admin).await.expect("the rows load");
    let row = rows.iter().find(|r| r.account_id == account && r.machine_id == rig.machine).expect("the stored row");
    assert_eq!(row.values, [0, 105, 0, 0, 40, 0]);
    // A fresh registry seeded from the table continues the totals and does not reflush the seed.
    let reloaded = Traffic::default();
    for r in &rows {
        reloaded.seed(r.account_id, &r.machine_id, r.values);
    }
    assert!(reloaded.drain_deltas().is_empty(), "the seed is not a delta");
    reloaded.entry(account, &rig.machine).tunnel_out.fetch_add(9, Ordering::Relaxed);
    let next = reloaded.drain_deltas();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].add, [0, 0, 0, 0, 0, 9]);
    assert_eq!(reloaded.snapshot().iter().find(|r| r.machine_id == rig.machine).expect("the row").values, [0, 105, 0, 0, 40, 9]);
    sqlx::query("DELETE FROM traffic WHERE machine_id = $1").bind(&rig.machine).execute(&rig.admin).await.unwrap();
    rig.cleanup().await;
}

/// The traffic design of 2026-12-07: the admin traffic API reports the account x machine rows and
/// the per-account and per-machine rollups (the wire total adds both hops); a request without a
/// session is refused. The administrator gate itself is the shared `admin_session` of the other
/// admin routes (a member is 403 admin_required, covered by the accounts tests).
#[tokio::test]
async fn admin_traffic_reports_rows_and_rollups() {
    let Some(rig) = rig("tunnel-traffic-api", TunnelConfig::default()).await else { return };
    let account = rig.account_id().await;
    rig.accounts.set_admin(&rig.name, true).await.expect("the account is an administrator");
    let cookie = rig.cookie().await;
    let traffic = rig.hub.tunnels().traffic();
    traffic.entry(account, &rig.machine).browser_wire_out.fetch_add(100, Ordering::Relaxed);
    traffic.entry(account, &rig.machine).browser_wire_in.fetch_add(30, Ordering::Relaxed);
    traffic.entry(account, &rig.machine).tunnel_in.fetch_add(40, Ordering::Relaxed);
    traffic.entry(account, &rig.machine).tunnel_out.fetch_add(20, Ordering::Relaxed);
    let (status, json) = rig.hub_get("/api/v0/admin/traffic", &cookie).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let row = json["rows"].as_array().expect("rows").iter().find(|r| r["machineId"] == json!(rig.machine)).expect("the row");
    assert_eq!(row["accountName"], json!(rig.name));
    assert_eq!(row["browserWireOut"], json!(100));
    assert_eq!(row["total"], json!(190), "the wire total of both hops: {row}");
    assert!(json["byAccount"].as_array().expect("byAccount").iter().any(|r| r["accountId"] == json!(account) && r["total"] == json!(190)));
    assert!(json["byMachine"].as_array().expect("byMachine").iter().any(|r| r["machineId"] == json!(rig.machine) && r["total"] == json!(190)));
    let (status, _) = rig.hub_get("/api/v0/admin/traffic", "not-a-session").await;
    assert!(status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN, "no session is refused: {status}");
    rig.cleanup().await;
}
// ===== The browser event bus (T4 of docs/designs/hub-event-bus-2026-12-07.md) =====

/// Open the bus WebSocket with the Hub cookie and an Origin (None omits it). Returns the
/// socket on 101, or the refusal status. The Origin must be the public origin, not the TCP
/// port the rig happens to serve on.
async fn bus_connect(rig: &Rig, cookie: &str, origin: Option<&str>) -> Result<Ws, u16> {
    let stream = tokio::net::TcpStream::connect(rig.addr).await.expect("the rig is served");
    let mut builder = Request::builder()
        .uri(format!("ws://{}/api/v0/bus", rig.addr))
        .header(header::HOST, "127.0.0.1:50590")
        .header(header::COOKIE, format!("{}={cookie}", sessions::COOKIE_NAME))
        .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("Sec-WebSocket-Version", "13")
        .header("Upgrade", "websocket")
        .header("Connection", "Upgrade");
    if let Some(origin) = origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    let request = builder.body(()).expect("a request");
    match tokio_tungstenite::client_async(request, tokio_tungstenite::MaybeTlsStream::Plain(stream)).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => Err(response.status().as_u16()),
        Err(e) => panic!("the bus handshake failed: {e}"),
    }
}

/// The next text frame as JSON (a close or binary fails the read).
async fn bus_json(stream: &mut WsStream) -> Value {
    let message = tokio::time::timeout(WAIT, stream.next()).await.expect("a frame within the wait").expect("the socket stays open").expect("no ws error");
    match message {
        WsMessage::Text(text) => serde_json::from_str(&text).expect("JSON"),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

/// Read frames until a text one satisfies the predicate (binary samples and other text skip).
async fn bus_until(stream: &mut WsStream, mut pred: impl FnMut(&Value) -> bool) -> Value {
    loop {
        let message = tokio::time::timeout(WAIT, stream.next()).await.expect("a frame within the wait").expect("the socket stays open").expect("no ws error");
        if let WsMessage::Text(text) = message {
            let value: Value = serde_json::from_str(&text).expect("JSON");
            if pred(&value) {
                return value;
            }
        }
    }
}

/// The bus refuses a missing cookie, a missing or foreign Origin (CSWSH: a same-site neighbor
/// port is same-site but cross-origin), and an account without a second factor; the public
/// origin opens it.
#[tokio::test]
async fn bus_auth_origin_and_factor() {
    let Some(rig) = rig("bus-auth", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    let no_cookie = bus_connect(&rig, "not-a-session", Some(ORIGIN)).await;
    assert!(matches!(no_cookie, Err(401) | Err(403)), "no session refused: {no_cookie:?}");
    assert_eq!(bus_connect(&rig, &cookie, None).await.unwrap_err(), 403, "missing Origin refused");
    assert_eq!(bus_connect(&rig, &cookie, Some("http://evil.example")).await.unwrap_err(), 403);
    // CSWSH: a same-site neighbor (same IP, different port) is same-site, cross-origin.
    assert_eq!(bus_connect(&rig, &cookie, Some("http://127.0.0.1:50591")).await.unwrap_err(), 403, "the neighbor port is cross-origin");
    let ws = bus_connect(&rig, &cookie, Some(ORIGIN)).await.expect("the bus opens");
    drop(ws);
    // An account without a second factor: locked_session refuses 403 second_factor_required.
    let plain = format!("{}-plain", rig.name);
    rig.accounts.add(&plain).await.unwrap();
    rig.accounts.set_password(&plain, PASSWORD).await.unwrap();
    let (status, _, plain_cookie) = rig.login_cookie(json!({ "account": plain, "password": PASSWORD, "keep": false, "client": "web" })).await;
    assert_eq!(status, StatusCode::OK);
    let plain_cookie = plain_cookie.expect("a cookie");
    assert_eq!(bus_connect(&rig, &plain_cookie, Some(ORIGIN)).await.unwrap_err(), 403, "no factor refused");
    sqlx::query("DELETE FROM account_sessions WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&plain).execute(&rig.admin).await.unwrap();
    sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&plain).execute(&rig.admin).await.unwrap();
    rig.cleanup().await;
}

/// Subscribe delivers the ack and the snapshot (the presence rows are the REST machines list);
/// a forged accountId field, a foreign machine filter and too many topics are refused.
#[tokio::test]
async fn bus_subscribe_filter_and_snapshot() {
    let Some(rig) = rig("bus-sub", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.cookie().await;
    rig.grant().await;
    let account = rig.account_id().await;
    let ws = bus_connect(&rig, &cookie, Some(ORIGIN)).await.expect("the bus opens");
    let (mut sink, mut stream) = ws.split();
    sink.send(WsMessage::text(json!({ "t": "subscribe", "id": "s1", "topics": ["presence", "traffic", "activity"] }).to_string())).await.unwrap();
    let ack = bus_json(&mut stream).await;
    assert_eq!(ack["t"], json!("subscribed"));
    assert_eq!(ack["id"], json!("s1"));
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.begin") && v["topic"] == json!("presence")).await;
    let row = bus_until(&mut stream, |v| v["t"] == json!("machine.row")).await;
    assert_eq!(row["row"]["id"], json!(rig.machine));
    assert_eq!(row["row"]["online"], json!(true));
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end") && v["topic"] == json!("presence")).await;
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end") && v["topic"] == json!("traffic")).await;
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end") && v["topic"] == json!("activity")).await;
    let (_, rest) = rig.hub_get("/api/v0/machines", &cookie).await;
    assert_eq!(rest["machines"][0]["id"], json!(rig.machine), "the snapshot matches the REST list");
    // A forged accountId field is refused (the account is bound by the session).
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["presence"], "accountId": account + 1 }).to_string())).await.unwrap();
    assert_eq!(bus_until(&mut stream, |v| v["t"] == json!("error")).await["code"], json!("invalid_request"));
    // A foreign machine filter is refused.
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["presence"], "machine": "dsh-foreign" }).to_string())).await.unwrap();
    assert_eq!(bus_until(&mut stream, |v| v["t"] == json!("error")).await["code"], json!("machine_not_allowed"));
    // More than three topics.
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["presence", "traffic", "activity", "presence"] }).to_string())).await.unwrap();
    assert_eq!(bus_until(&mut stream, |v| v["t"] == json!("error")).await["code"], json!("too_many_topics"));
    sink.send(WsMessage::text(json!({ "t": "ping" }).to_string())).await.unwrap();
    assert_eq!(bus_until(&mut stream, |v| v["t"] == json!("pong")).await["t"], json!("pong"));
    rig.cleanup().await;
}

/// A logout closes the bus connection of the session (kick_session), and the expiry sweep
/// closes a connection whose sign-in expired (re-resolving the full LiveSession).
#[tokio::test]
async fn bus_logout_and_expiry_close() {
    let Some(rig) = rig("bus-close", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    let ws = bus_connect(&rig, &cookie, Some(ORIGIN)).await.expect("the bus opens");
    let (mut sink, mut stream) = ws.split();
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["presence"] }).to_string())).await.unwrap();
    bus_until(&mut stream, |v| v["t"] == json!("subscribed")).await;
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end")).await;
    assert_eq!(rig.hub.tunnels().bus().conn_count(), 1);
    rig.accounts.logout(&cookie).await.unwrap();
    let closed = tokio::time::timeout(WAIT, stream.next()).await.expect("the close within the wait").expect("a frame").expect("no error");
    assert!(matches!(closed, WsMessage::Close(_)), "logout closes the bus: {closed:?}");
    tokio::time::timeout(WAIT, async { while rig.hub.tunnels().bus().conn_count() > 0 { tokio::time::sleep(Duration::from_millis(10)).await } }).await.expect("the registration released");

    // A fresh connection whose sign-in expires: the sweep closes it.
    let cookie2 = rig.cookie().await;
    let ws2 = bus_connect(&rig, &cookie2, Some(ORIGIN)).await.expect("the bus opens again");
    let (_sink2, mut stream2) = ws2.split();
    let live = rig.accounts.whoami(&cookie2).await.unwrap();
    rig.now.store(live.expires_at_ms + 1, Ordering::SeqCst);
    let closed = rig.hub.tunnels().bus().expire_connections(Some(&rig.accounts), rig.hub.now_ms()).await;
    assert_eq!(closed, 1, "the expired sign-in closes");
    let frame = tokio::time::timeout(WAIT, stream2.next()).await.expect("the close within the wait").expect("a frame").expect("no error");
    assert!(matches!(frame, WsMessage::Close(_)), "expiry closes the bus: {frame:?}");
    rig.cleanup().await;
}

/// A grant revoke drops that ONE machine's presence subscription; the other machine's
/// subscription and the bus connection stay (the own traffic continues regardless).
#[tokio::test]
async fn bus_grant_revoke_filters_one_machine() {
    let Some(rig) = rig("bus-revoke", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    let account = rig.account_id().await;
    let machine2 = format!("{}-second", rig.machine);
    machine_grants::grant(&rig.admin, &rig.machine, account, Some("test"), None).await.unwrap();
    machine_grants::grant(&rig.admin, &machine2, account, Some("test"), None).await.unwrap();
    let ws = bus_connect(&rig, &cookie, Some(ORIGIN)).await.expect("the bus opens");
    let (mut sink, mut stream) = ws.split();
    sink.send(WsMessage::text(json!({ "t": "subscribe", "id": "a", "topics": ["presence"], "machine": rig.machine }).to_string())).await.unwrap();
    bus_until(&mut stream, |v| v["t"] == json!("subscribed")).await;
    sink.send(WsMessage::text(json!({ "t": "subscribe", "id": "b", "topics": ["presence"], "machine": machine2 }).to_string())).await.unwrap();
    bus_until(&mut stream, |v| v["t"] == json!("subscribed")).await;
    let bus = rig.hub.tunnels().bus();
    assert_eq!(bus.conn_count(), 1);
    let dropped = bus.revoke_machine(account, &rig.machine);
    assert_eq!(dropped, 1);
    bus.publish_text(account, json!({ "t": "presence.invalidate", "machineId": rig.machine, "at": rig.hub.now_ms() }));
    bus.publish_text(account, json!({ "t": "machine.online", "machineId": machine2, "name": "second", "at": rig.hub.now_ms() + 1 }));
    let event = bus_until(&mut stream, |v| v["t"] == json!("machine.online")).await;
    assert_eq!(event["machineId"], json!(machine2), "the other machine continues");
    assert_eq!(bus.conn_count(), 1, "the bus stays open");
    // A presence event for the revoked machine is not delivered (its subscription is gone).
    bus.publish_text(account, json!({ "t": "machine.online", "machineId": rig.machine, "name": "first", "at": rig.hub.now_ms() + 2 }));
    sink.send(WsMessage::text(json!({ "t": "ping" }).to_string())).await.unwrap();
    assert_eq!(bus_until(&mut stream, |v| v["t"] == json!("pong")).await["t"], json!("pong"), "no revoked-machine event arrived before the pong");
    sqlx::query("DELETE FROM machine_grants WHERE machine_id = $1").bind(&machine2).execute(&rig.admin).await.unwrap();
    rig.cleanup().await;
}

/// A broadcast lag sends a resync signal and the connection recovers (no permanent stale):
/// a fresh event after the resync still arrives.
#[tokio::test]
async fn bus_lag_sends_resync_and_recovers() {
    let Some(rig) = rig("bus-lag", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    let account = rig.account_id().await;
    let ws = bus_connect(&rig, &cookie, Some(ORIGIN)).await.expect("the bus opens");
    let (mut sink, mut stream) = ws.split();
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["presence"] }).to_string())).await.unwrap();
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end")).await;
    let bus = rig.hub.tunnels().bus();
    let now = rig.hub.now_ms();
    for i in 0..400 {
        bus.publish_text(account, json!({ "t": "machine.online", "machineId": format!("m{i}"), "at": now + i }));
    }
    let resync = bus_until(&mut stream, |v| v["t"] == json!("resync")).await;
    assert!(resync["topics"].as_array().expect("topics").iter().any(|t| *t == json!("presence")));
    bus.publish_text(account, json!({ "t": "machine.online", "machineId": "fresh", "at": now + 1000 }));
    let event = bus_until(&mut stream, |v| v["t"] == json!("machine.online") && v["machineId"] == json!("fresh")).await;
    assert_eq!(event["machineId"], json!("fresh"));
    rig.cleanup().await;
}

/// The bus carries nothing beyond the account's own machines, activity and traffic: an event
/// published to another account's channel never reaches this connection.
#[tokio::test]
async fn bus_is_account_scoped() {
    let Some(rig) = rig("bus-scope", TunnelConfig::default()).await else { return };
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let cookie = rig.cookie().await;
    rig.grant().await;
    let account = rig.account_id().await;
    let ws = bus_connect(&rig, &cookie, Some(ORIGIN)).await.expect("the bus opens");
    let (mut sink, mut stream) = ws.split();
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["presence", "activity"] }).to_string())).await.unwrap();
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end") && v["topic"] == json!("activity")).await;
    let bus = rig.hub.tunnels().bus();
    let now = rig.hub.now_ms();
    bus.publish_text(account + 1, json!({ "t": "machine.online", "machineId": "foreign", "at": now }));
    bus.publish_text(account + 1, json!({ "t": "activity.record", "id": 999, "kind": "sign_in.ok", "atMs": now }));
    bus.publish_text(account, json!({ "t": "machine.online", "machineId": rig.machine, "at": now + 1 }));
    let event = bus_until(&mut stream, |v| v["t"] == json!("machine.online")).await;
    assert_eq!(event["machineId"], json!(rig.machine), "only the own account's event arrives");
    sink.send(WsMessage::text(json!({ "t": "ping" }).to_string())).await.unwrap();
    bus_until(&mut stream, |v| v["t"] == json!("pong")).await;
    rig.cleanup().await;
}

// ===== The presence producer (T5 of docs/designs/hub-event-bus-2026-12-07.md) =====

/// Subscribe the bus presence topic and drain its snapshot, leaving the stream at the live edge.
async fn bus_presence(rig: &Rig, cookie: &str) -> (WsSink, WsStream) {
    let ws = bus_connect(rig, cookie, Some(ORIGIN)).await.expect("the bus opens");
    let (mut sink, mut stream) = ws.split();
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["presence"] }).to_string())).await.unwrap();
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end") && v["topic"] == json!("presence")).await;
    // The clock advances past the snapshot read (as a real clock does): a producer event after
    // this is strictly newer than the snapshot, so the snapshot dedupe passes it.
    rig.now.fetch_add(1, Ordering::SeqCst);
    (sink, stream)
}

/// machine.online reaches the grant holder; the audience is exactly the machines-list holders.
#[tokio::test]
async fn presence_online_reaches_the_grant_holder() {
    let Some(rig) = rig("pres-online", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    rig.grant().await;
    let account = rig.account_id().await;
    assert_eq!(dsh_remote_hub::tunnel::registry::Tunnels::presence_audience(&rig.admin, &rig.machine).await, vec![account]);
    let (_sink, mut stream) = bus_presence(&rig, &cookie).await;
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let event = bus_until(&mut stream, |v| v["t"] == json!("machine.online")).await;
    assert_eq!(event["machineId"], json!(rig.machine));
    assert_eq!(event["name"], json!("The fake gate's machine"), "the announced name");
    rig.cleanup().await;
}

/// A pending join is visible only to its issuer: machine.joined carries joinId and matchCode and
/// reaches the issuer's bus; the confirmation then publishes machine.confirmed.
#[tokio::test]
async fn presence_joined_pending_visible_only_to_issuer() {
    let Some(rig) = rig("pres-joined", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    let account = rig.account_id().await;
    let (status, body) = hub_post(&rig, "/api/v0/machines/join", &cookie, json!({ "name": "Laptop" }).to_string().into_bytes()).await;
    assert_eq!(status, StatusCode::OK);
    let issued: Value = serde_json::from_slice(&body).unwrap();
    let ticket = issued["ticket"].as_str().unwrap().to_owned();
    let join_id = issued["joinId"].as_str().unwrap().to_owned();
    let (_sink, mut stream) = bus_presence(&rig, &cookie).await;
    // Before the machine takes the ticket the pending row names no machine: the audience is empty.
    assert!(dsh_remote_hub::tunnel::registry::Tunnels::presence_audience(&rig.admin, &rig.machine).await.is_empty(), "no audience before the take");
    let key = Key::new(71);
    let (mut gsink, mut gstream) = gate_socket(&rig, &key.gate_hello(&rig.machine, 1, rig.hub.now_ms(), Some(&ticket))).await;
    text_frame(&mut gstream, "welcome").await;
    gsink.send(WsMessage::text(serde_json::to_string(&ConnectionMessage::machine(rig.machine.clone(), "Laptop", json!({ "dsh": "test" }))).unwrap())).await.unwrap();
    text_frame(&mut gstream, "tunnel-ready").await;
    // The take names the machine: the pending audience is its issuer alone.
    assert_eq!(dsh_remote_hub::tunnel::registry::Tunnels::presence_audience(&rig.admin, &rig.machine).await, vec![account]);
    let joined = bus_until(&mut stream, |v| v["t"] == json!("machine.joined")).await;
    assert_eq!(joined["machineId"], json!(rig.machine));
    assert_eq!(joined["joinId"], json!(join_id));
    let code = machine_join::match_code(&sessions::token_hash(&ticket), &key.bytes());
    assert_eq!(joined["matchCode"], json!(code));
    // The confirmation grants the account and publishes machine.confirmed.
    rig.proved(&cookie).await;
    let (status, body) = hub_post(&rig, "/api/v0/machines/join/confirm", &cookie, json!({ "machineId": rig.machine, "matchCode": code }).to_string().into_bytes()).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let confirmed = bus_until(&mut stream, |v| v["t"] == json!("machine.confirmed")).await;
    assert_eq!(confirmed["machineId"], json!(rig.machine));
    assert_eq!(dsh_remote_hub::tunnel::registry::Tunnels::presence_audience(&rig.admin, &rig.machine).await, vec![account]);
    rig.cleanup().await;
}

/// machine.left reaches the former holder: the audience is captured BEFORE the leave deletes the
/// grants, so the holder still hears of it though the audience is empty afterwards.
#[tokio::test]
async fn presence_left_reaches_the_former_holder() {
    let Some(rig) = rig("pres-left", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    rig.grant().await;
    let (_sink, mut stream) = bus_presence(&rig, &cookie).await;
    let mut gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    bus_until(&mut stream, |v| v["t"] == json!("machine.online")).await;
    gate.outbox.send(json!({ "t": "machine-leave" }).to_string()).await.expect("queued");
    let left = bus_until(&mut stream, |v| v["t"] == json!("machine.left")).await;
    assert_eq!(left["machineId"], json!(rig.machine));
    let (code, _) = gate.closed().await;
    assert_eq!(code, 1008);
    assert!(dsh_remote_hub::tunnel::registry::Tunnels::presence_audience(&rig.admin, &rig.machine).await.is_empty(), "the grants are gone after the leave");
    rig.cleanup().await;
}

/// machine.removed reaches the former holder when the Hub revokes the machine (the audience is
/// captured before the leave deletes the grants).
#[tokio::test]
async fn presence_removed_reaches_the_former_holder() {
    let Some(rig) = rig("pres-removed", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    rig.grant().await;
    let (_sink, mut stream) = bus_presence(&rig, &cookie).await;
    let mut gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    bus_until(&mut stream, |v| v["t"] == json!("machine.online")).await;
    rig.proved(&cookie).await;
    let path = format!("/api/v0/machines/{}/revoke", rig.machine);
    let (status, _) = hub_post(&rig, &path, &cookie, b"{}".to_vec()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let removed = bus_until(&mut stream, |v| v["t"] == json!("machine.removed")).await;
    assert_eq!(removed["machineId"], json!(rig.machine));
    let (code, _) = gate.closed().await;
    assert_eq!(code, 1008);
    rig.cleanup().await;
}

/// An expired grant is still in the audience (the machines list shows it as expired): its holder
/// receives the machine's presence, and the snapshot row is marked expired.
#[tokio::test]
async fn presence_expired_grant_still_listed() {
    let Some(rig) = rig("pres-expired", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    let account = rig.account_id().await;
    let now = rig.hub.now_ms();
    machine_grants::grant(&rig.admin, &rig.machine, account, Some("test"), Some((now - 1_000) as i64)).await.unwrap();
    assert_eq!(dsh_remote_hub::tunnel::registry::Tunnels::presence_audience(&rig.admin, &rig.machine).await, vec![account], "an expired grant is still listed");
    let ws = bus_connect(&rig, &cookie, Some(ORIGIN)).await.expect("the bus opens");
    let (mut sink, mut stream) = ws.split();
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["presence"] }).to_string())).await.unwrap();
    let row = bus_until(&mut stream, |v| v["t"] == json!("machine.row")).await;
    assert_eq!(row["row"]["id"], json!(rig.machine));
    assert_eq!(row["row"]["expired"], json!(true), "the snapshot row is expired");
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end")).await;
    rig.now.fetch_add(1, Ordering::SeqCst);
    let _gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    let event = bus_until(&mut stream, |v| v["t"] == json!("machine.online")).await;
    assert_eq!(event["machineId"], json!(rig.machine), "the expired holder still receives presence");
    rig.cleanup().await;
}

// ===== The activity producer (T6 of docs/designs/hub-event-bus-2026-12-07.md) =====

/// A subject-self record arrives on the member's bus with the gate's IP masked: the machine
/// revokes the member's access (actor=machine, subject=member), the member hears of it, and the
/// gate's address never reaches the member.
#[tokio::test]
async fn activity_subject_self_arrives_and_gate_ip_masked() {
    let Some(rig) = rig("act-subject", TunnelConfig::default()).await else { return };
    let cookie = rig.cookie().await;
    rig.grant().await;
    let member = rig.account_id().await;
    let ws = bus_connect(&rig, &cookie, Some(ORIGIN)).await.expect("the bus opens");
    let (mut sink, mut stream) = ws.split();
    sink.send(WsMessage::text(json!({ "t": "subscribe", "topics": ["activity"] }).to_string())).await.unwrap();
    bus_until(&mut stream, |v| v["t"] == json!("snapshot.end") && v["topic"] == json!("activity")).await;
    rig.now.fetch_add(1, Ordering::SeqCst);
    let mut gate = connect_gate(&rig, &[]).await.expect("the tunnel opens");
    gate.outbox.send(json!({ "t": "revoke-access", "account": member.to_string() }).to_string()).await.expect("queued");
    let record = bus_until(&mut stream, |v| v["t"] == json!("activity.record") && v["kind"] == json!(kind::ACCESS_REVOKED)).await;
    assert_eq!(record["kind"], json!(kind::ACCESS_REVOKED));
    assert!(record["id"].as_i64().is_some(), "the record id is included");
    assert!(record.get("ip").is_none(), "the gate's IP never reaches the member: {record}");
    assert_eq!(record["actorKind"], json!("machine"));
    // revoke-access ends the account's streams, not the machine's tunnel: the gate stays open.
    drop(gate);
    rig.cleanup().await;
}

/// The push predicate and masking, exercised through the record hook and raw account receivers:
/// subject-self arrives (IP masked), actor-self/subject-self arrives (own IP shown), a
/// cross-account record never reaches the member, an admin actor-self/subject-other record stays
/// pull for the actor but reaches the subject, and a renewal is not pushed.
#[tokio::test]
async fn activity_push_predicate_and_masking() {
    let Some(rig) = rig("act-predicate", TunnelConfig::default()).await else { return };
    let bus = rig.hub.tunnels().bus();
    let member = rig.account_id().await;
    let other = member + 100_000; // a synthetic second account (the push needs no account row)
    let mut member_rx = bus.receiver(member);
    let mut other_rx = bus.receiver(other);
    let pool = rig.accounts.pool();
    let now = rig.hub.now_ms();
    let ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7));
    let text = |rx: &mut tokio::sync::broadcast::Receiver<Arc<dsh_remote_hub::bus::BusEvent>>| -> Value {
        loop {
            match rx.try_recv() {
                Ok(event) => match &*event {
                    dsh_remote_hub::bus::BusEvent::Text(value) => return value.clone(),
                    dsh_remote_hub::bus::BusEvent::Sample(_) => continue,
                },
                Err(e) => panic!("expected a published record: {e}"),
            }
        }
    };
    let silent = |rx: &mut tokio::sync::broadcast::Receiver<Arc<dsh_remote_hub::bus::BusEvent>>| {
        match rx.try_recv() {
            Ok(event) => panic!("expected silence, got {event:?}"),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {}
            Err(tokio::sync::broadcast::error::TryRecvError::Closed) => {}
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
        }
    };
    // subject-self, actor-other (a machine): the member hears of it, the gate IP masked.
    assert!(audit::record(pool, now, Event::new(kind::ACCESS_REVOKED, Actor::Machine(rig.machine.clone())).subject(member).ip(ip), Some(&bus)).await);
    let ev = text(&mut member_rx);
    assert_eq!((ev["t"].as_str(), ev["kind"].as_str()), (Some("activity.record"), Some(kind::ACCESS_REVOKED)));
    assert!(ev.get("ip").is_none(), "actor-other IP masked");
    silent(&mut other_rx);
    // actor-self/subject-self: the member's own sign-in, its own IP shown.
    assert!(audit::record(pool, now, Event::new(kind::SIGN_IN_OK, Actor::Account(member)).subject(member).ip(ip), Some(&bus)).await);
    let ev = text(&mut member_rx);
    assert_eq!(ev["kind"], json!(kind::SIGN_IN_OK));
    assert_eq!(ev["ip"], json!(ip.to_string()), "the own IP is shown");
    // cross-account: another account's own sign-in never reaches the member.
    assert!(audit::record(pool, now, Event::new(kind::SIGN_IN_OK, Actor::Account(other)).subject(other).ip(ip), Some(&bus)).await);
    silent(&mut member_rx);
    assert_eq!(text(&mut other_rx)["kind"], json!(kind::SIGN_IN_OK));
    // admin actor-self/subject-other: the actor does not get the push (it stays pull), the subject does.
    assert!(audit::record(pool, now, Event::new(kind::ACCESS_REVOKED, Actor::Account(member)).subject(other).ip(ip), Some(&bus)).await);
    silent(&mut member_rx);
    let ev = text(&mut other_rx);
    assert_eq!(ev["kind"], json!(kind::ACCESS_REVOKED));
    assert!(ev.get("ip").is_none(), "the admin actor's IP is masked for the subject");
    // a renewal is not pushed (best-effort boundary): it appears on the next REST resync.
    assert!(audit::record(pool, now, Event::new(kind::ACCESS_RENEWED, Actor::Account(member)).subject(member).machine(&rig.machine), Some(&bus)).await);
    silent(&mut member_rx);
    // The CLI path (no bus) writes the record but pushes nothing.
    assert!(audit::record(pool, now, Event::new(kind::SIGN_OUT, Actor::Account(member)).subject(member), None).await);
    silent(&mut member_rx);
    rig.cleanup().await;
}

// ===== The traffic pull routes (T7 of docs/designs/hub-event-bus-2026-12-07.md) =====

/// Seed an account x machine's counters and flush them to BOTH tables at the rig's clock, so the
/// aggregation (today/month/lifetime/trend) has bucket rows to sum.
async fn seed_traffic(rig: &Rig, account: i64, machine: &str, wire_out: u64, tunnel_in: u64) {
    let traffic = rig.hub.tunnels().traffic();
    traffic.entry(account, machine).browser_wire_out.fetch_add(wire_out, Ordering::Relaxed);
    traffic.entry(account, machine).tunnel_in.fetch_add(tunnel_in, Ordering::Relaxed);
    traffic_store::flush_deltas(&rig.admin, &traffic.drain_deltas(), rig.hub.now_ms()).await.expect("the deltas flush to both tables");
}

/// The member traffic route is own-only: it sums the session account's counters and nobody
/// else's, a forged accountId query is ignored, and the member is refused the admin route.
#[tokio::test]
async fn account_traffic_own_only_and_admin_refused() {
    let Some(rig) = rig("traffic-own", TunnelConfig::default()).await else { return };
    let member = rig.account_id().await;
    let other_name = format!("{}-other", rig.name);
    rig.accounts.add(&other_name).await.unwrap();
    // The first account in a fresh test database is promoted automatically.
    rig.accounts.set_admin(&other_name, true).await.unwrap();
    rig.accounts.set_admin(&rig.name, false).await.unwrap();
    let other: i64 = sqlx::query_scalar("SELECT id FROM accounts WHERE name = $1").bind(&other_name).fetch_one(&rig.admin).await.unwrap();
    let other_machine = format!("{}-other-m", rig.machine);
    seed_traffic(&rig, member, &rig.machine, 100, 40).await; // member total 140
    seed_traffic(&rig, other, &other_machine, 500, 0).await; // other total 500
    let cookie = rig.cookie().await;
    let (status, json) = rig.hub_get("/api/v0/account/traffic", &cookie).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["total"]["total"], json!(140), "the member's own lifetime total only: {json}");
    assert_eq!(json["summary"]["total"], json!(140), "the default period is all");
    assert_eq!(json["period"], json!("all"));
    assert_eq!(json["rows"].as_array().expect("rows").len(), 1, "only the member's machine");
    assert_eq!(json["rows"][0]["machineId"], json!(rig.machine));
    // A forged accountId query is ignored: the account is bound from the session.
    let (status, json) = rig.hub_get(&format!("/api/v0/account/traffic?accountId={other}"), &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["total"]["total"], json!(140), "the forged accountId changes nothing");
    // The member is refused the admin route.
    let (status, _) = rig.hub_get("/api/v0/admin/traffic", &cookie).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member is not an administrator");
    sqlx::query("DELETE FROM traffic WHERE machine_id = $1").bind(&other_machine).execute(&rig.admin).await.unwrap();
    sqlx::query("DELETE FROM traffic_buckets WHERE machine_id = $1").bind(&other_machine).execute(&rig.admin).await.unwrap();
    sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&other_name).execute(&rig.admin).await.unwrap();
    rig.cleanup().await;
}

/// The admin route stays backward compatible (rows/byAccount/byMachine) and gains the period
/// summary, local sums and trend; period and tzOffset are validated.
#[tokio::test]
async fn admin_traffic_backward_compatible_and_period() {
    let Some(rig) = rig("traffic-admin", TunnelConfig::default()).await else { return };
    let account = rig.account_id().await;
    rig.accounts.set_admin(&rig.name, true).await.unwrap();
    let cookie = rig.cookie().await;
    seed_traffic(&rig, account, &rig.machine, 100, 40).await; // total 140
    let (status, json) = rig.hub_get("/api/v0/admin/traffic", &cookie).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    // Backward compatible: the rows and rollups are unchanged.
    let row = json["rows"].as_array().expect("rows").iter().find(|r| r["machineId"] == json!(rig.machine)).expect("the row");
    assert_eq!(row["total"], json!(140));
    assert!(json["byAccount"].as_array().expect("byAccount").iter().any(|r| r["accountId"] == json!(account) && r["total"] == json!(140)));
    assert!(json["byMachine"].as_array().expect("byMachine").iter().any(|r| r["machineId"] == json!(rig.machine)));
    // The added aggregation fields (admin-wide sums race parallel tests in the shared database,
    // so the lifetime total is at least this rig's; the period and trend shape are exact).
    assert_eq!(json["period"], json!("all"));
    assert_eq!(json["tzOffset"], json!(0));
    assert!(json["summary"]["total"].as_u64().expect("summary") >= 140);
    assert_eq!(json["trend"]["hourly"].as_array().expect("hourly").len(), 24);
    assert_eq!(json["trend"]["daily"].as_array().expect("daily").len(), 30);
    // period=today and a valid tzOffset.
    let (status, json) = rig.hub_get("/api/v0/admin/traffic?period=today&tzOffset=480", &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((json["period"].as_str(), json["tzOffset"].as_i64()), (Some("today"), Some(480)));
    assert!(json["summary"]["total"].as_u64().expect("today summary") >= 140);
    // Validation: an out-of-range tzOffset and an unknown period are 400.
    let (status, _) = rig.hub_get("/api/v0/admin/traffic?tzOffset=9999", &cookie).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = rig.hub_get("/api/v0/admin/traffic?period=bogus", &cookie).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    rig.cleanup().await;
}

/// The member route summarizes the selected period exactly (own counters), zero-fills the trend,
/// validates tzOffset, and refuses a request without a session.
#[tokio::test]
async fn account_traffic_period_summary_and_validation() {
    let Some(rig) = rig("traffic-period", TunnelConfig::default()).await else { return };
    let account = rig.account_id().await;
    seed_traffic(&rig, account, &rig.machine, 100, 40).await; // total 140
    let cookie = rig.cookie().await;
    let (status, json) = rig.hub_get("/api/v0/account/traffic?period=today&tzOffset=480", &cookie).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!((json["period"].as_str(), json["tzOffset"].as_i64()), (Some("today"), Some(480)));
    assert_eq!(json["summary"]["total"], json!(140), "today's own bytes");
    assert_eq!(json["today"]["total"], json!(140));
    assert_eq!(json["month"]["total"], json!(140));
    assert_eq!(json["total"]["total"], json!(140));
    assert_eq!(json["trend"]["hourly"].as_array().expect("hourly").len(), 24);
    assert_eq!(json["trend"]["daily"].as_array().expect("daily").len(), 30);
    // period=month selects the month sum.
    let (status, json) = rig.hub_get("/api/v0/account/traffic?period=month", &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["summary"]["total"], json!(140));
    // Validation and the session gate.
    let (status, _) = rig.hub_get("/api/v0/account/traffic?tzOffset=-721", &cookie).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = rig.hub_get("/api/v0/account/traffic", "not-a-session").await;
    assert!(status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN, "no session refused: {status}");
    rig.cleanup().await;
}

