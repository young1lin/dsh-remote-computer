//! Hub admission (`docs/implement/hub-admission-2026-12-02.md`, narrowed on 2026-12-05 in
//! `docs/implement/hub-admin-2026-12-05.md`) against real PostgreSQL, run only when `DRC_PG_URL`
//! is set (environment or `../../.env`): the login takes the web client only (a plugin or a cli
//! login is a bad request), and the account device routes are no API; a hello whose `auth.session`
//! carries an account session is refused and pins nothing; an allowlisted key joins without an
//! account until its row is revoked, whatever `room` its hello names (the member only enters the
//! signed statement); an id claimed under another key, a replayed nonce and a changed key are
//! refused and write nothing; an account without a second factor signs in, but its routes stay
//! locked until a factor is on, while device-key admission is untouched. The Hub's own router runs
//! on a loopback port of this process; every account and allowlist row is deleted at the end.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use base64::Engine;
use dsh_remote_hub::{
    accounts::{Accounts, PasswordPolicy},
    allowlist,
    conn::{ConnConfig, ADMISSION_REFUSED, SESSION_HELLO_REFUSED},
    dotenv,
    hub::{Admission, Hub, PeerCounts, CLOSE_ADMISSION, CLOSE_KEY_CHANGED, CLOSE_REPLAY},
    router::{router, AppState, PublicOrigin, CSRF_HEADER, CSRF_VALUE},
    sessions, store::Store, totp,
};
use ed25519_dalek::{Signer, SigningKey};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sqlx::postgres::PgPool;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message as WsMessage};
use tower::ServiceExt;

/// The key the test stores seal authenticator secrets under: one key for every store of a
/// test, as a Hub and its command line share one key file.
fn test_key() -> dsh_remote_hub::sealed::Sealer {
    dsh_remote_hub::sealed::Sealer::new(&[7; dsh_remote_hub::sealed::KEY_BYTES])
}

const PASSWORD: &str = "correct horse battery staple";
const PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 9)), 40000);
const ORIGIN: &str = "http://127.0.0.1:50590";
const WAIT: Duration = Duration::from_secs(10);
/// The `room` member a gate's hello carries: a fixed value the Hub only verifies inside the
/// signature (the member stays on the wire, page-tunnel/0).
const HELLO_ROOM: &str = "Home";

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Rig {
    app: Router,
    accounts: Arc<Accounts>,
    hub: Arc<Hub>,
    admin: PgPool,
    now: Arc<AtomicU64>,
    /// The account's two-step sign-in secret (base32): the login helper sends its codes.
    secret: Mutex<String>,
    name: String,
    /// `ws://127.0.0.1:<port>/tunnel` of this rig's served router (the gate's WebSocket; its hello is admitted like every hello).
    url: String,
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
}

/// A PostgreSQL-backed Hub in `admission` mode with the full router (the cheap test policy, a
/// controllable clock `days` after 2023-11-14, an account of its own), served on a loopback port
/// so that `/tunnel` upgrades run for real; `None` (after a note) when DRC_PG_URL is unset.
async fn rig(tag: &str, days: u64, admission: Admission) -> Option<Rig> {
    let Some(pg) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("skipped: DRC_PG_URL is not set (in-memory Hub)");
        return None;
    };
    let store = Store::connect(&pg).await.expect("connect + migrate");
    let pool = store.pool().expect("a connected store has a pool").clone();
    let admin = sqlx::postgres::PgPoolOptions::new().max_connections(2).connect(&pg).await.unwrap();
    let now = Arc::new(AtomicU64::new(1_700_000_000_000 + days * 86_400_000));
    let clock = {
        let now = now.clone();
        Arc::new(move || now.load(Ordering::SeqCst)) as dsh_remote_hub::hub::Clock
    };
    let hub = Arc::new(Hub::with_clock_and_store(clock.clone(), store));
    hub.set_admission(admission);
    let accounts = Arc::new(Accounts::new(pool, PasswordPolicy::TEST, clock).with_secrets(test_key()));
    // As the Hub binary wires it: a session the store ends closes the sockets it admitted (finding 3).
    accounts.end_sessions_through(hub.clone());
    let name = format!("{tag}-{}-{}", std::process::id(), nanos() % 1_000_000_000);
    // The tests run in parallel against one database and the allowlist rows and key pins are
    // keyed by device id: every test names device ids of its own.
    accounts.add(&name).await.expect("add the account");
    accounts.set_password(&name, PASSWORD).await.expect("set the password (the Hub command line's fallback)");
    // The owner's rule of 2026-12-03: an account without two-step sign-in joins nothing, so the
    // rig's account turns it on (a pending secret verified with the code of the rig's clock); the
    // test of the rule turns it off with `totp_off`.
    let account_id = sqlx::query_scalar::<_, i64>("SELECT id FROM accounts WHERE name = $1").bind(&name).fetch_one(&admin).await.unwrap();
    let setup = accounts.totp_setup(account_id).await.expect("a pending secret");
    accounts.totp_verify(account_id, &totp::code(&setup.secret, now.load(Ordering::SeqCst)).expect("the secret is base32")).await.expect("two-step sign-in on");
    let secret = Mutex::new(setup.secret);
    let state = AppState { hub: hub.clone(), conn: ConnConfig::default(), origin: PublicOrigin::parse(ORIGIN).unwrap(), accounts: Some(accounts.clone()), tunnel: dsh_remote_hub::tunnel::TunnelState::default() };
    let app = router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind a loopback port");
    let addr = listener.local_addr().expect("the bound address");
    let served = app.clone();
    tokio::spawn(async move { axum::serve(listener, served.into_make_service_with_connect_info::<SocketAddr>()).await.expect("the Hub serves") });
    Some(Rig { app, accounts, hub, admin, now, secret, name, url: format!("ws://{addr}/tunnel") })
}

impl Rig {
    async fn call(&self, method: &str, uri: &str, headers: &[(&str, String)], body: Option<Value>) -> (StatusCode, HeaderMap, Value) {
        let mut builder = Request::builder().method(method).uri(uri).header("host", "127.0.0.1:50590");
        for (name, value) in headers {
            builder = builder.header(*name, value);
        }
        let body = body.as_ref().map(|v| v.to_string()).unwrap_or_default();
        let mut request = builder.body(Body::from(body)).expect("a plain request");
        request.extensions_mut().insert(ConnectInfo(PEER));
        let response = self.app.clone().oneshot(request).await.expect("the router answers");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.expect("a bounded body");
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, headers, json)
    }

    fn csrf(&self) -> Vec<(&'static str, String)> {
        vec![(CSRF_HEADER, CSRF_VALUE.to_owned())]
    }

    /// Log in naming `client` (`None` is the web client) and return the response. Two-step
    /// sign-in is on for the rig's account: the clock moves one step first and the login carries
    /// that step's code, so no code is replayed; with the factor off the code is ignored.
    async fn login(&self, client: Option<&str>) -> (StatusCode, HeaderMap, Value) {
        self.now.fetch_add(totp::STEP_MS, Ordering::SeqCst);
        let code = totp::code(&self.secret.lock().unwrap(), self.now.load(Ordering::SeqCst)).expect("the secret is base32");
        let mut body = json!({ "account": self.name, "password": PASSWORD, "totp": code });
        if let Some(client) = client {
            body["client"] = json!(client);
        }
        self.call("POST", "/api/v0/login", &self.csrf(), Some(body)).await
    }

    /// Two-step sign-in off for the account (the owner's rule of 2026-12-03 then refuses it).
    async fn totp_off(&self) {
        self.accounts.totp_disable(self.account_id().await).await.expect("two-step sign-in off");
    }


    /// The session cookie value of a web login (43 base64url characters).
    async fn cookie(&self) -> String {
        let (status, headers, body) = self.login(None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let set = headers.get(header::SET_COOKIE).expect("the web login sets the cookie").to_str().unwrap();
        let value = set.split(';').next().unwrap().split_once('=').unwrap().1.to_owned();
        assert_eq!(value.len(), 43, "32 bytes, unpadded base64url");
        value
    }

    fn cookie_header(&self, value: &str) -> Vec<(&'static str, String)> {
        vec![(header::COOKIE.as_str(), format!("{}={value}", sessions::COOKIE_NAME))]
    }

    async fn account_id(&self) -> i64 {
        sqlx::query_scalar("SELECT id FROM accounts WHERE name = $1").bind(&self.name).fetch_one(&self.admin).await.unwrap()
    }

    /// Forget the allowlist rows of these device ids (an aborted earlier run may have left
    /// them); each test names device ids no other test uses.
    async fn forget_allowlist(&self, devices: &[&str]) {
        for device in devices {
            sqlx::query("DELETE FROM device_allowlist WHERE device_id = $1").bind(device).execute(&self.admin).await.unwrap();
        }
    }

    /// Forget the key pinned for these device ids (an aborted earlier run may have left them).
    async fn forget_pins(&self, devices: &[&str]) {
        for device in devices {
            sqlx::query("DELETE FROM device_keys WHERE device_id = $1").bind(device).execute(&self.admin).await.unwrap();
        }
    }

    async fn cleanup(&self, devices: &[&str]) {
        self.forget_allowlist(devices).await;
        self.forget_pins(devices).await;
        sqlx::query("DELETE FROM account_sessions WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&self.name).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&self.name).execute(&self.admin).await.unwrap();
    }
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// A device identity key (a fixed seed per call) with its base64url public key.
struct Key {
    signing: SigningKey,
    public: String,
}

impl Key {
    fn new(seed: u8) -> Self {
        let signing = SigningKey::from_bytes(&[seed; 32]);
        let public = b64(&signing.verifying_key().to_bytes());
        Self { signing, public }
    }

    fn public_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    /// A signed hello of `device` naming `room`, shaped like a gate's; `session` is the sixth signed
    /// member the Hub refuses since 2026-12-05.
    fn hello(&self, room: &str, device: &str, role: drc_protocol::Role, session: Option<&str>, nonce: u8, ts: u64) -> Value {
        let nonce = b64(&[nonce; 32]);
        let statement = drc_protocol::hello_auth_statement_with_session(room, device, role, &nonce, session, ts);
        let sig = b64(&self.signing.sign(statement.as_bytes()).to_bytes());
        let mut auth = json!({ "keyId": "identity-1", "pub": self.public, "sig": sig, "ts": ts, "nonce": nonce });
        if let Some(session) = session {
            auth["session"] = json!(session);
        }
        json!({ "t": "hello", "role": role.as_str(), "deviceId": device, "name": device, "room": room, "caps": ["drc.pagetunnel.v0"], "auth": auth })
    }
}

/// Open a socket to the rig's Hub, sending these headers on the upgrade; the HTTP status of a
/// refused upgrade (`101` when the socket opens).
async fn connect(rig: &Rig, headers: &[(&'static str, String)]) -> Result<(Ws, u16), u16> {
    let mut request = rig.url.as_str().into_client_request().expect("a ws URL");
    for (name, value) in headers {
        request.headers_mut().insert(*name, value.parse().expect("a header value"));
    }
    match tokio_tungstenite::connect_async(request).await {
        Ok((ws, response)) => Ok((ws, response.status().as_u16())),
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => Err(response.status().as_u16()),
        Err(e) => panic!("the upgrade failed otherwise: {e}"),
    }
}

/// Send a hello and read its answer: the first JSON frame, `welcome` when admitted and
/// `error` otherwise. A refusal is followed by the Hub's Close frame, returned with it; an
/// admitted socket stays open (`None`).
async fn hello_answer(ws: &mut Ws, hello: &Value) -> (Vec<Value>, Option<(u16, String)>) {
    ws.send(WsMessage::text(hello.to_string())).await.expect("the hello is sent");
    loop {
        match tokio::time::timeout(WAIT, ws.next()).await.expect("the Hub answers within the wait") {
            Some(Ok(WsMessage::Text(text))) => {
                let frame: Value = serde_json::from_str(text.as_str()).expect("a JSON frame");
                if frame["t"] == "error" {
                    return (vec![frame], Some(wait_for_close(ws).await));
                }
                return (vec![frame], None);
            }
            Some(Ok(WsMessage::Close(Some(frame)))) => panic!("the Hub closed the socket before answering: {} {}", u16::from(frame.code), frame.reason),
            Some(Ok(_)) => {}
            Some(Err(e)) => panic!("the socket failed: {e}"),
            None => panic!("the socket ended before an answer"),
        }
    }
}

async fn wait_for_close(ws: &mut Ws) -> (u16, String) {
    loop {
        match tokio::time::timeout(WAIT, ws.next()).await.expect("the Hub closes within the wait") {
            Some(Ok(WsMessage::Close(Some(frame)))) => return (u16::from(frame.code), frame.reason.to_string()),
            Some(Ok(_)) => {}
            Some(Err(e)) => panic!("the socket failed: {e}"),
            None => panic!("the socket ended without a close frame"),
        }
    }
}

/// The login takes the web client only (2026-12-05): a plugin or cli login, the token in the
/// body, is a bad request; the web login sets the cookie and answers no token; a `fingerprint`
/// member of an older page is ignored; the device routes are gone.
#[tokio::test]
async fn the_login_takes_the_web_client_only_and_the_device_routes_are_gone() {
    let Some(rig) = rig("login-client", 800, Admission::Closed).await else { return };
    for client in ["plugin", "cli", "bogus"] {
        let (status, headers, body) = rig.login(Some(client)).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{client}: {body}");
        assert_eq!(body["message"], "client must be \"web\": this Hub signs accounts in on the web only");
        assert!(headers.get(header::SET_COOKIE).is_none(), "no cookie for {client}");
    }
    for client in [None, Some("web")] {
        let (status, headers, body) = rig.login(client).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(headers.get(header::SET_COOKIE).is_some(), "the web login sets the cookie");
        assert_eq!(body, json!({ "account": rig.name, "expiresAt": rig.now.load(Ordering::SeqCst) + 12 * 3600_000 }), "no token in the body");
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    }
    rig.now.fetch_add(totp::STEP_MS, Ordering::SeqCst);
    let code = totp::code(&rig.secret.lock().unwrap(), rig.now.load(Ordering::SeqCst)).unwrap();
    let (status, _, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": rig.name, "password": PASSWORD, "totp": code, "fingerprint": "v".repeat(80) }))).await;
    assert_eq!(status, StatusCode::OK, "an older page's fingerprint is ignored: {body}");
    let cookie = rig.cookie().await;
    let (_, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert!(whoami.get("device").is_none(), "whoami names no device: {whoami}");
    // The first account can be promoted when this fixture starts against an empty database.
    let is_admin: bool = sqlx::query_scalar("SELECT is_admin FROM accounts WHERE name = $1")
        .bind(&rig.name)
        .fetch_one(&rig.admin)
        .await
        .unwrap();
    assert_eq!((whoami["admin"].as_bool(), whoami["passkeysAvailable"].as_bool()), (Some(is_admin), Some(false)), "{whoami}");
    for (method, path) in [("GET", "/api/v0/devices"), ("POST", "/api/v0/devices/revoke"), ("POST", "/api/v0/devices/name")] {
        let mut headers = rig.csrf();
        headers.extend(rig.cookie_header(&cookie));
        let (_, _, body) = rig.call(method, path, &headers, Some(json!({ "deviceId": "x" }))).await;
        assert!(body.get("devices").is_none() && body.get("ok").is_none(), "{method} {path} is no API: {body}");
    }
    rig.cleanup(&[]).await;
}

/// A hello whose `auth.session` carries an account session is refused in closed mode
/// (2026-12-05): the signature verifies, but nothing is pinned and the peer table stays empty; the
/// same key without the session, allowlisted, joins.
#[tokio::test]
async fn a_hello_that_carries_an_account_session_is_refused_and_pins_nothing() {
    let Some(rig) = rig("session-hello", 1000, Admission::Closed).await else { return };
    rig.forget_allowlist(&["dev-session"]).await;
    rig.forget_pins(&["dev-session"]).await;
    let cookie = rig.cookie().await;
    let key = Key::new(21);
    let now = rig.now.load(Ordering::SeqCst);
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &key.hello(HELLO_ROOM, "dev-session", drc_protocol::Role::Host, Some(&cookie), 1, now)).await;
    assert_eq!((frames[0]["code"].as_str(), frames[0]["message"].as_str()), (Some("unauthorized"), Some(SESSION_HELLO_REFUSED)), "{}", frames[0]);
    assert_eq!(close, Some((1008, CLOSE_ADMISSION.to_owned())));
    assert!(!rig.hub.is_pinned("dev-session"), "nothing pinned");
    assert_eq!(rig.hub.peer_counts(), PeerCounts::default(), "the peer table stays empty");
    // Allowlisted, the same session in the hello is still refused: an allowlisted key does not
    // launder a session.
    allowlist::allow(rig.accounts.pool(), "dev-session", &key.public_bytes(), "lead-1", Some("the operator")).await.expect("allow the key");
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &key.hello(HELLO_ROOM, "dev-session", drc_protocol::Role::Host, Some(&cookie), 2, now)).await;
    assert_eq!((frames[0]["message"].as_str(), close), (Some(SESSION_HELLO_REFUSED), Some((1008, CLOSE_ADMISSION.to_owned()))));
    // Without it: admitted.
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &key.hello(HELLO_ROOM, "dev-session", drc_protocol::Role::Host, None, 3, now)).await;
    assert_eq!(frames[0]["t"], "welcome", "{}", frames[0]);
    assert!(close.is_none());
    rig.cleanup(&["dev-session"]).await;
}

#[tokio::test]
async fn an_allowlisted_key_joins_without_an_account_until_its_row_is_revoked() {
    let Some(rig) = rig("allowlist", 1200, Admission::Closed).await else { return };
    let key = Key::new(23);
    let now = rig.now.load(Ordering::SeqCst);
    let pool = rig.accounts.pool().clone();
    // An aborted earlier run may have left the row behind: the test starts from a clean slate.
    rig.forget_allowlist(&["dev-cli"]).await;
    rig.forget_pins(&["dev-cli"]).await;
    // Not allowlisted: refused with the admission text.
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &key.hello(HELLO_ROOM, "dev-cli", drc_protocol::Role::Host, None, 1, now)).await;
    assert_eq!(frames[0]["message"], ADMISSION_REFUSED, "{}", frames[0]);
    assert_eq!(close, Some((1008, CLOSE_ADMISSION.to_owned())));
    allowlist::allow(&pool, "dev-cli", &key.public_bytes(), "lead-1", Some("the operator")).await.expect("allow the key");
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &key.hello(HELLO_ROOM, "dev-cli", drc_protocol::Role::Host, None, 2, now)).await;
    assert_eq!(frames[0]["t"], "welcome", "{}", frames[0]);
    assert!(close.is_none(), "the socket stays open");
    // The same device id under another key: refused as a changed key.
    let other = Key::new(24);
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &other.hello(HELLO_ROOM, "dev-cli", drc_protocol::Role::Host, None, 3, now)).await;
    assert_eq!(frames[0]["code"], "unauthorized");
    assert_eq!(close, Some((1008, CLOSE_KEY_CHANGED.to_owned())));
    // The operator revokes the row: the key is an unknown device again.
    assert!(allowlist::revoke(&pool, "dev-cli").await.unwrap());
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &key.hello(HELLO_ROOM, "dev-cli", drc_protocol::Role::Host, None, 4, now)).await;
    assert_eq!(frames[0]["message"], ADMISSION_REFUSED);
    assert_eq!(close, Some((1008, CLOSE_ADMISSION.to_owned())));
    assert!(!allowlist::revoke(&pool, "dev-cli").await.unwrap(), "no live row left");
    rig.cleanup(&["dev-cli"]).await;
}

/// The `room` a hello names only enters its signed statement. An allowlisted key is admitted
/// whatever it names and pinned for the device id; another key under the id is a changed key
/// whatever it names, and a key the allowlist row does not hold changes nothing for the admitted
/// gate.
#[tokio::test]
async fn an_allowlisted_key_joins_whatever_room_its_hello_names() {
    let Some(rig) = rig("any-room", 1300, Admission::Closed).await else { return };
    let device = format!("dev-roomless-{}", nanos() % 1_000_000);
    rig.forget_allowlist(&[&device]).await;
    rig.forget_pins(&[&device]).await;
    let key = Key::new(25);
    let now = rig.now.load(Ordering::SeqCst);
    allowlist::allow(rig.accounts.pool(), &device, &key.public_bytes(), "office-pc", Some(&rig.name)).await.expect("allow the key");
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &key.hello("Office", &device, drc_protocol::Role::Host, None, 1, now)).await;
    assert_eq!(frames[0]["t"], "welcome", "{}", frames[0]);
    assert!(close.is_none());
    assert!(rig.hub.is_pinned(&device), "pinned for the device id");
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &Key::new(26).hello(HELLO_ROOM, &device, drc_protocol::Role::Host, None, 2, now)).await;
    assert_eq!((frames[0]["code"].as_str(), close), (Some("unauthorized"), Some((1008, CLOSE_KEY_CHANGED.to_owned()))));
    assert_eq!(rig.hub.peer_counts().host, 1, "the admitted gate keeps its socket");
    rig.cleanup(&[&device]).await;
}

/// Review fix, finding 1 (scenarios A and B), without accounts since 2026-12-05: another key
/// claims an allowlisted device id. Before the host joined (A) and after it joined (B) the hello
/// is refused as a changed key, nothing is pinned under the claimant's key, the allowlist row
/// stays under its own key, and the host keeps its socket.
#[tokio::test]
async fn a_hello_that_claims_an_allowlisted_device_id_under_another_key_writes_nothing() {
    let Some(rig) = rig("claim", 1500, Admission::Closed).await else { return };
    let now = rig.now.load(Ordering::SeqCst);
    let pool = rig.accounts.pool().clone();
    let host = Key::new(31);
    let claimant = Key::new(32);
    rig.forget_allowlist(&["dev-host"]).await;
    rig.forget_pins(&["dev-host"]).await;
    allowlist::allow(&pool, "dev-host", &host.public_bytes(), "lead-1", Some("the operator")).await.expect("allow the key");
    let wrote_nothing = || async {
        let pinned: i64 = sqlx::query_scalar("SELECT count(*) FROM device_keys WHERE device_id = 'dev-host' AND public_key = $1").bind(claimant.public_bytes().as_slice()).fetch_one(&rig.admin).await.unwrap();
        assert_eq!(pinned, 0, "the claimant's key was never pinned for the device id");
        let live: Option<Vec<u8>> = sqlx::query_scalar("SELECT public_key FROM device_allowlist WHERE device_id = 'dev-host' AND revoked_at IS NULL").fetch_optional(&rig.admin).await.unwrap();
        assert_eq!(live.as_deref(), Some(host.public_bytes().as_slice()), "the allowlist row is live under the allowlisted key");
    };
    // Scenario A: the allowlisted host has not joined yet.
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &claimant.hello(HELLO_ROOM, "dev-host", drc_protocol::Role::Host, None, 1, now)).await;
    assert_eq!((frames[0]["code"].as_str(), close), (Some("unauthorized"), Some((1008, CLOSE_KEY_CHANGED.to_owned()))));
    wrote_nothing().await;
    assert_eq!(rig.hub.peer_counts(), PeerCounts::default(), "the table is empty");
    // The real host joins under the allowlisted key.
    let (mut host_ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut host_ws, &host.hello(HELLO_ROOM, "dev-host", drc_protocol::Role::Host, None, 1, now)).await;
    assert_eq!(frames[0]["t"], "welcome", "{}", frames[0]);
    assert!(close.is_none());
    // Scenario B: the host is joined; the same claim is refused again and the host keeps its socket.
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &claimant.hello(HELLO_ROOM, "dev-host", drc_protocol::Role::Host, None, 2, now)).await;
    assert_eq!((frames[0]["code"].as_str(), close), (Some("unauthorized"), Some((1008, CLOSE_KEY_CHANGED.to_owned()))));
    wrote_nothing().await;
    assert_eq!(rig.hub.peer_counts().host, 1, "the host's socket stays");
    assert!(tokio::time::timeout(Duration::from_millis(300), host_ws.next()).await.is_err(), "the host heard nothing");
    // A replayed nonce of the host's own key is refused too, and the first connection stays.
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &host.hello(HELLO_ROOM, "dev-host", drc_protocol::Role::Host, None, 1, now)).await;
    assert_eq!((frames[0]["code"].as_str(), close), (Some("unauthorized"), Some((1008, CLOSE_REPLAY.to_owned()))));
    assert_eq!(rig.hub.peer_counts().host, 1, "the first connection stays the live one");
    rig.cleanup(&["dev-host"]).await;
}

/// The owner's rule of 2026-12-03 (19:37, widened at 20:35): a second factor on - two-step
/// sign-in, or a registered passkey - before the account does anything else. With both off the
/// account still signs in, but whoami says so (`passkeys: 0`, `secondFactorOn: false`) and its
/// session locks the account routes (403 `second_factor_required`, pointing to Sign-in
/// security), the Origin rule still first; device-key admission is untouched. A registered
/// passkey is the other factor: the same session unlocks.
#[tokio::test]
async fn an_account_without_a_second_factor_signs_in_but_its_routes_stay_locked() {
    let Some(rig) = rig("second-factor", 1800, Admission::Closed).await else { return };
    rig.forget_allowlist(&["dev-allow"]).await;
    rig.forget_pins(&["dev-allow"]).await;
    let now = rig.now.load(Ordering::SeqCst);
    let key = Key::new(61);
    rig.totp_off().await;
    let cookie = rig.cookie().await;
    let (status, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{whoami}");
    assert_eq!((whoami["totpEnabled"].as_bool(), whoami["passkeys"].as_i64(), whoami["secondFactorOn"].as_bool()), (Some(false), Some(0), Some(false)), "{whoami}");
    let locked = "Turn on two-step sign-in or register a passkey first (Sign-in security, /security); machines and account management stay locked until then";
    let (status, _, body) = rig.call("GET", "/api/v0/machines", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["error"].as_str(), body["message"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required"), Some(locked)), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/account/password", &rig.cookie_header(&cookie), Some(json!({ "password": "a new long password" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("csrf_header_missing")), "{body}");
    let mut signed = rig.csrf();
    signed.extend(rig.cookie_header(&cookie));
    let (status, _, body) = rig.call("POST", "/api/v0/account/password", &signed, Some(json!({ "password": "a new long password" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{body}");
    // Device-key admission is untouched: an allowlisted key joins while no factor is on.
    allowlist::allow(rig.accounts.pool(), "dev-allow", &key.public_bytes(), "lead-1", None).await.expect("allow the key");
    let (mut ws, _) = connect(&rig, &[]).await.expect("the socket opens");
    let (frames, close) = hello_answer(&mut ws, &key.hello(HELLO_ROOM, "dev-allow", drc_protocol::Role::Host, None, 3, now)).await;
    assert_eq!(frames[0]["t"], "welcome", "{}", frames[0]);
    assert!(close.is_none(), "the socket stays open");
    // A registered passkey is the other factor: with two-step sign-in still off, the same
    // session unlocks.
    let inserted = sqlx::query("INSERT INTO passkeys (account_id, credential_id, credential, public_key, algorithm, name) VALUES ($1, decode(md5($2::text), 'hex'), '{}'::jsonb, '{}'::jsonb, 'Ed25519', 'Test key')").bind(rig.account_id().await).bind(&rig.name).execute(&rig.admin).await.expect("a passkey row");
    assert_eq!(inserted.rows_affected(), 1);
    let (status, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{whoami}");
    assert_eq!((whoami["totpEnabled"].as_bool(), whoami["passkeys"].as_i64(), whoami["secondFactorOn"].as_bool()), (Some(false), Some(1), Some(true)), "{whoami}");
    let (status, _, body) = rig.call("GET", "/api/v0/machines", &rig.cookie_header(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/account/password", &signed, Some(json!({ "password": "a new long password" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required")), "past the lock, up to the proof gate: {body}");
    rig.cleanup(&["dev-allow"]).await;
}
