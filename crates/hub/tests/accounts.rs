//! The account and web routes against real PostgreSQL, run only when `DRC_PG_URL` is set (environment
//! or `../../.env`): the account routes of the router (a wrong password 401 that counts, the
//! fifth failure 423 for 15 minutes, a correct login setting a cookie whose value is in no table,
//! whoami without the cookie 401, logout revoking at once, expiry and "Keep me signed in", the
//! per-IP rate limit, the Origin boundary) and the static routes (index with the CSP, the favicon,
//! 404 elsewhere). Every account uses a name unique to the run and is deleted at the end. The
//! password cost is the cheap test policy; the production parameters are pinned by the unit
//! test of `accounts::PasswordPolicy::PAIRING`. The web signs in with the password (200, the
//! cookie, a body without the token); since 2026-12-05 it is the only password client. TOTP (record `docs/implement/hub-totp-2026-12-03.md`): the setup,
//! verify and disable routes of a signed-in account, the password login's second factor (missing,
//! wrong and replayed codes, the next step), and the Hub command line's `account totp`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use dsh_remote_hub::{
    accounts::{AccountError, Accounts, PasswordPolicy},
    conn::ConnConfig,
    dotenv,
    hub::Hub,
    router::{router, AppState, PublicOrigin, CSRF_HEADER, CSRF_VALUE},
    sessions,
    store::Store,
    totp,
};
use serde_json::{json, Value};
use sqlx::postgres::PgPool;
use tower::ServiceExt;

/// The key the test stores seal authenticator secrets under: one key for every store of a
/// test, as a Hub and its command line share one key file.
fn test_key() -> dsh_remote_hub::sealed::Sealer {
    dsh_remote_hub::sealed::Sealer::new(&[7; dsh_remote_hub::sealed::KEY_BYTES])
}

const PASSWORD: &str = "correct horse battery staple";
const PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), 40000);
/// Another address of the same session: a proof of two-step sign-in is bound to the IP that proved.
const PEER2: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2)), 40000);

struct Rig {
    app: Router,
    accounts: Arc<Accounts>,
    admin: PgPool,
    now: Arc<AtomicU64>,
    name: String,
}

/// The duration of lock level `level` in milliseconds (15 minutes, 1 hour, 1 day).
fn lock_minutes_so_far(level: i64) -> u64 {
    match level {
        1 => 15 * 60_000,
        2 => 60 * 60_000,
        _ => 24 * 60 * 60_000,
    }
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
}

/// A router over a PostgreSQL-backed Hub with the cheap test policy and a controllable clock;
/// `None` (after a note) when DRC_PG_URL is unset. The account `name` exists already. The fake
/// clock starts `days` after 2023-11-14, and every test uses its own `days` (100 apart):
/// `sessions::prune` is global, so the sweeps that `sessions_expire_after_12_hours...` runs,
/// dated by its own clock (day 0, advanced to day 30), delete every session row that expires
/// before that instant; a rig on a clock 100 days or more later keeps its rows (2026-12-03: the
/// `totp` rigs on days 3 to 5 lost their sessions to those sweeps, `bad_credentials` on the next
/// request). A revoked row counts from its revocation (the real clock), far after those sweeps.
async fn rig(prefix: &str, days: u64) -> Option<Rig> {
    let Some(url) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("skipped: DRC_PG_URL is not set (in-memory Hub)");
        return None;
    };
    let store = Store::connect(&url).await.expect("connect + migrate");
    let pool = store.pool().expect("a connected store has a pool").clone();
    let admin = sqlx::postgres::PgPoolOptions::new().max_connections(2).connect(&url).await.unwrap();
    let now = Arc::new(AtomicU64::new(1_700_000_000_000 + days * 86_400_000));
    let clock = {
        let now = now.clone();
        Arc::new(move || now.load(Ordering::SeqCst)) as dsh_remote_hub::hub::Clock
    };
    let hub = Arc::new(Hub::with_clock_and_store(clock.clone(), store));
    let accounts = Arc::new(Accounts::new(pool, PasswordPolicy::TEST, clock).with_secrets(test_key()));
    let name = format!("{prefix}-{}-{}", std::process::id(), nanos() % 1_000_000_000);
    accounts.add(&name).await.expect("add the account");
    accounts.set_password(&name, PASSWORD).await.expect("set the password (the Hub command line's fallback)");
    let state = AppState {
        hub,
        conn: ConnConfig::default(),
        origin: PublicOrigin::parse("http://127.0.0.1:50590").unwrap(),
                accounts: Some(accounts.clone()),
    tunnel: dsh_remote_hub::tunnel::TunnelState::default(),
    };
    let app = router(state);
    Some(Rig { app, accounts, admin, now, name })
}

impl Rig {
    fn advance_ms(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    async fn call(&self, method: &str, uri: &str, headers: &[(&str, String)], body: Option<Value>) -> (StatusCode, HeaderMap, Value) {
        self.call_from(PEER, method, uri, headers, body).await
    }

    /// `call` from the address `peer`.
    async fn call_from(&self, peer: SocketAddr, method: &str, uri: &str, headers: &[(&str, String)], body: Option<Value>) -> (StatusCode, HeaderMap, Value) {
        let mut builder = Request::builder().method(method).uri(uri).header("host", "127.0.0.1:50590");
        for (name, value) in headers {
            builder = builder.header(*name, value);
        }
        let body = body.as_ref().map(|v| v.to_string()).unwrap_or_default();
        let mut request = builder.body(Body::from(body)).expect("a plain request");
        request.extensions_mut().insert(ConnectInfo(peer));
        let response = self.app.clone().oneshot(request).await.expect("the router answers");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.expect("a bounded body");
        let text = String::from_utf8_lossy(&bytes).to_string();
        let json = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, headers, json)
    }

    fn csrf(&self) -> Vec<(&'static str, String)> {
        vec![(CSRF_HEADER, CSRF_VALUE.to_owned())]
    }

    fn now_ms(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }

    /// The web client's password login (no client named), with an authenticator code when
    /// given.
    async fn web_login(&self, totp: Option<&str>) -> (StatusCode, HeaderMap, Value) {
        let mut body = json!({ "account": self.name, "password": PASSWORD });
        if let Some(code) = totp {
            body["totp"] = json!(code);
        }
        self.call("POST", "/api/v0/login", &self.csrf(), Some(body)).await
    }

    /// The headers of a signed-in web client's request: the cookie and the CSRF header.
    fn signed(&self, cookie: &str) -> Vec<(&'static str, String)> {
        vec![(CSRF_HEADER, CSRF_VALUE.to_owned()), (header::COOKIE.as_str(), format!("{}={cookie}", sessions::COOKIE_NAME))]
    }

    /// `POST /api/v0/prove` for the session `cookie` with the code of `secret` at the next step
    /// (the clock moves one step first, so no code is replayed): single-use, or a trusted device
    /// for seven days when `remember`. Asserts the 200.
    async fn prove(&self, cookie: &str, secret: &str, remember: bool) {
        self.advance_ms(totp::STEP_MS);
        let mut body = json!({ "code": totp::code(secret, self.now_ms()).expect("the secret is base32") });
        if remember {
            body["remember"] = json!(true);
        }
        let (status, _, body) = self.call("POST", "/api/v0/prove", &self.signed(cookie), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the proof: {body}");
    }

    /// The web client's password login with `password` (no second factor).
    async fn login(&self, password: &str) -> (StatusCode, HeaderMap, Value) {
        self.call("POST", "/api/v0/login", &self.csrf(), Some(json!({ "account": self.name, "password": password }))).await
    }

    /// Log in and return the session cookie's value.
    async fn login_ok(&self) -> String {
        let (status, headers, body) = self.login(PASSWORD).await;
        assert_eq!(status, StatusCode::OK, "a correct login is 200: {body}");
        set_cookie_value(&headers)
    }

    /// Whether the rig's account is an administrator: the first account of an empty Hub is one
    /// (2026-12-05), so it depends on what the shared database holds when the rig starts.
    async fn is_admin(&self) -> bool {
        sqlx::query_scalar("SELECT is_admin FROM accounts WHERE name = $1").bind(&self.name).fetch_one(&self.admin).await.unwrap()
    }

    fn cookie_header(&self, value: &str) -> Vec<(&'static str, String)> {
        vec![(header::COOKIE.as_str(), format!("{}={value}", sessions::COOKIE_NAME))]
    }

    fn other(&self, name: &'static str, value: &str) -> Vec<(&'static str, String)> {
        vec![(name, value.to_owned())]
    }

    async fn account_id(&self) -> i64 {
        sqlx::query_scalar("SELECT id FROM accounts WHERE name = $1").bind(&self.name).fetch_one(&self.admin).await.unwrap()
    }

    async fn account_state(&self, sql: &str) -> Value {
        sqlx::query_scalar::<_, Value>(&format!("SELECT row_to_json(t) FROM (SELECT {sql} FROM accounts WHERE name = $1) t"))
            .bind(&self.name)
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }

    async fn cleanup(&self) {
        sqlx::query("DELETE FROM account_invitations WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&self.name).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM audit_events WHERE subject_account_id = (SELECT id FROM accounts WHERE name = $1) OR actor_account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&self.name).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM account_sessions WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&self.name).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&self.name).execute(&self.admin).await.unwrap();
    }
}

/// Every text, varchar, jsonb and bytea column of the public schema that contains `needle`
/// (bytea as escaped text too), as `table.column`.
async fn occurrences(pool: &PgPool, needle: &str) -> Vec<String> {
    let columns: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT table_name, column_name, data_type FROM information_schema.columns \
         WHERE table_schema = 'public' AND data_type IN ('text', 'character varying', 'jsonb', 'bytea') ORDER BY 1, 2",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut hits = Vec::new();
    for (table, column, kind) in columns {
        let predicate = if kind == "bytea" { "position($1 in encode(c, 'escape')) > 0" } else { "position($1 in c::text) > 0" };
        let sql = format!("SELECT count(*) FROM \"{table}\" t, LATERAL (SELECT t.\"{column}\" AS c) l WHERE {predicate}");
        let count: i64 = sqlx::query_scalar(&sql).bind(needle).fetch_one(pool).await.unwrap();
        if count > 0 {
            hits.push(format!("{table}.{column}"));
        }
    }
    hits
}

#[tokio::test]
async fn wrong_password_is_401_and_counts_then_the_fifth_failure_locks_for_15_minutes() {
    let Some(rig) = rig("lockout", 0).await else { return };
    for n in 1..=4 {
        let (status, headers, body) = rig.login("wrong password").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "attempt {n}");
        assert_eq!(body["error"], "bad_credentials");
        assert!(headers.get(header::SET_COOKIE).is_some(), "a 401 clears a stale cookie");
        let state = rig.account_state("failed_logins, lock_level, locked_until").await;
        assert_eq!((state["failed_logins"].as_i64(), state["lock_level"].as_i64(), state["locked_until"].is_null()), (Some(n), Some(0), true));
    }
    let (status, headers, body) = rig.login("wrong password").await;
    assert_eq!(status, StatusCode::LOCKED, "the fifth failure locks");
    assert_eq!(body["error"], "locked");
    let retry = body["retryAfterMs"].as_u64().unwrap();
    assert_eq!(retry, 15 * 60_000);
    assert_eq!(headers.get(header::RETRY_AFTER).unwrap(), "900");
    let state = rig.account_state("failed_logins, lock_level, (extract(epoch FROM locked_until) * 1000)::bigint AS locked_until_ms").await;
    assert_eq!((state["failed_logins"].as_i64(), state["lock_level"].as_i64()), (Some(0), Some(1)));
    assert_eq!(state["locked_until_ms"].as_u64(), Some(rig.now.load(Ordering::SeqCst) + 15 * 60_000));

    // Locked: refused before any password work, even with the right password, and not counted.
    let (status, _, body) = rig.login(PASSWORD).await;
    assert_eq!((status, body["error"].as_str().unwrap()), (StatusCode::LOCKED, "locked"));
    assert_eq!(rig.account_state("failed_logins").await["failed_logins"], 0);

    // The ladder climbs across locks when no login succeeds in between: an hour, then a day,
    // and a day again (the top of the ladder).
    let mut level = 1;
    for minutes in [60, 24 * 60, 24 * 60] {
        rig.advance_ms(lock_minutes_so_far(level) + 1);
        for n in 1..=4 {
            let (status, _, body) = rig.login("wrong password").await;
            assert_eq!((status, body["error"].as_str().unwrap()), (StatusCode::UNAUTHORIZED, "bad_credentials"), "level {level}: attempt {n} before the fifth failure");
        }
        level += 1;
        let (status, _, body) = rig.login("wrong password").await;
        assert_eq!((status, body["error"].as_str().unwrap(), body["retryAfterMs"].as_u64().unwrap()), (StatusCode::LOCKED, "locked", minutes * 60_000), "level {level}");
        // The ladder tops at level 3: the fourth lock is a day again, not a fourth level.
        assert_eq!(rig.account_state("lock_level").await["lock_level"].as_i64(), Some(level.min(3)));
    }

    // The last lock passes: a correct login resets the ladder, and the next lock is 15 minutes again.
    rig.advance_ms(24 * 60 * 60_000 + 1);
    rig.login_ok().await;
    let state = rig.account_state("failed_logins, lock_level, locked_until").await;
    assert_eq!((state["failed_logins"].as_i64(), state["lock_level"].as_i64(), state["locked_until"].is_null()), (Some(0), Some(0), true));
    rig.advance_ms(61_000);
    for _ in 0..4 {
        let _ = rig.login("wrong password").await;
    }
    let (_, _, body) = rig.login("wrong password").await;
    assert_eq!((body["error"].as_str().unwrap(), body["retryAfterMs"].as_u64().unwrap()), ("locked", 15 * 60_000), "a success put the ladder back to its first rung");
    rig.cleanup().await;
}

#[tokio::test]
async fn a_login_sets_a_cookie_whose_value_is_in_no_table() {
    let Some(rig) = rig("cookie", 100).await else { return };
    let (status, headers, body) = rig.login(PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    let value = set_cookie_value(&headers);
    assert_eq!(body, json!({ "account": rig.name, "expiresAt": rig.now.load(Ordering::SeqCst) + 12 * 3600_000 }), "the token stays in the cookie: {body}");
    assert!(sessions::looks_like_cookie_value(&value), "{value}");

    // Stored: the SHA-256 of the value only; the password only as an Argon2id hash.
    let (hash, _count): (Vec<u8>, i64) = sqlx::query_as("SELECT s.token_hash, count(*) OVER () FROM account_sessions s JOIN accounts a ON a.id = s.account_id WHERE a.name = $1")
        .bind(&rig.name)
        .fetch_one(&rig.admin)
        .await
        .unwrap();
    assert_eq!(hash, sessions::token_hash(&value));
    let phc: String = sqlx::query_scalar("SELECT password_hash FROM accounts WHERE name = $1").bind(&rig.name).fetch_one(&rig.admin).await.unwrap();
    assert!(phc.starts_with("$argon2id$v=19$"), "the password is stored only as an Argon2id hash: {phc}");

    // Neither the cookie value nor the password appears in any column of any table.
    assert!(occurrences(&rig.admin, &value).await.is_empty(), "the cookie value is in a table");
    assert!(occurrences(&rig.admin, PASSWORD).await.is_empty(), "the password is in a table");
    assert_eq!(occurrences(&rig.admin, &phc).await, vec!["accounts.password_hash".to_owned()], "the scan does find what is stored");

    // whoami: 401 without the cookie, 200 with it, 401 with junk.
    let (status, _, body) = rig.call("GET", "/api/v0/whoami", &[], None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "bad_credentials");
    let (status, _, _body) = rig.call("GET", "/api/v0/whoami", &rig.other("cookie", &format!("{}={}", sessions::COOKIE_NAME, sessions::new_cookie_value())), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "another random value resolves to nothing");
    let (status, headers, body) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&value), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "account": rig.name, "sessionExpiresAt": rig.now.load(Ordering::SeqCst) + 12 * 3600_000, "admin": rig.is_admin().await, "totpEnabled": false, "passkeys": 0, "secondFactorOn": false, "passkeysAvailable": false, "rememberedProofUntil": null, "signInProofUntil": null }), "whoami: {body}");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    rig.cleanup().await;
}

#[tokio::test]
async fn logout_revokes_the_session_at_once() {
    let Some(rig) = rig("logout", 200).await else { return };
    let value = rig.login_ok().await;
    assert_eq!(rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&value), None).await.0, StatusCode::OK);
    let (status, _headers, _) = rig.call("POST", "/api/v0/logout", &rig.csrf(), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "logout without a cookie only clears it");
    let (status, headers, _) = rig.call("POST", "/api/v0/logout", &[(CSRF_HEADER, CSRF_VALUE.to_owned()), ("cookie", format!("{}={value}", sessions::COOKIE_NAME))], None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let cleared = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(cleared.contains("Max-Age=0") && cleared.contains("Expires=Thu, 01 Jan 1970"), "{cleared}");
    let (status, _, _) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&value), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the old cookie is refused at once");
    let revoked: Option<i64> = sqlx::query_scalar("SELECT (extract(epoch FROM revoked_at) * 1000)::bigint FROM account_sessions WHERE token_hash = $1")
        .bind(sessions::token_hash(&value).as_slice())
        .fetch_one(&rig.admin)
        .await
        .unwrap();
    assert!(revoked.is_some(), "the row is marked revoked, not deleted");
    let sessions: Vec<sessions::SessionRow> = rig.accounts.sessions_of(&rig.name).await.unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].token_hash, sessions::hex(&sessions::token_hash(&value)));
    assert!(sessions[0].revoked_at_ms.is_some() && sessions[0].client.is_none());
    assert!(!rig.accounts.revoke_session(&sessions[0].token_hash).await.unwrap(), "already revoked");
    rig.cleanup().await;
}

#[tokio::test]
async fn sessions_expire_after_12_hours_or_30_days_when_kept() {
    // The sweeps below are global and dated by this rig's clock (day 0 + 30 days at most): the
    // rig on the earliest clock keeps them from deleting a live row of a test on a later one.
    let Some(rig) = rig("expiry", 0).await else { return };
    let value = rig.login_ok().await;
    rig.advance_ms(12 * 3600_000 - 1);
    assert_eq!(rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&value), None).await.0, StatusCode::OK);
    rig.advance_ms(2);
    assert_eq!(rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&value), None).await.0, StatusCode::UNAUTHORIZED, "expired at 12 hours");

    let (status, headers, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": rig.name, "password": PASSWORD, "keepSignedIn": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["expiresAt"].as_u64(), Some(rig.now.load(Ordering::SeqCst) + 30 * 24 * 3600_000), "30 days with keepSignedIn");
    let kept = set_cookie_value(&headers);
    rig.advance_ms(29 * 24 * 3600_000);
    assert_eq!(rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&kept), None).await.0, StatusCode::OK, "still valid after 29 days");
    rig.advance_ms(24 * 3600_000 + 1);
    assert_eq!(rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&kept), None).await.0, StatusCode::UNAUTHORIZED);

    // The retention sweep (sessions::prune) deletes the rows dead for longer than the retention
    // and keeps the rest: here the 12-hour session has been dead for 30 days, the kept one for
    // a moment.
    assert_eq!(rig.accounts.sessions_of(&rig.name).await.unwrap().len(), 2, "a dead row stays listed until the sweep");
    let now = rig.now.load(Ordering::SeqCst);
    sessions::prune(&rig.admin, now - 30 * 86_400_000).await.unwrap();
    let rows = rig.accounts.sessions_of(&rig.name).await.unwrap();
    assert_eq!(rows.len(), 1, "only the row dead for 30 days went");
    // expires_at round-trips through timestamptz (a float), so allow one millisecond of drift.
    assert!((rows[0].expires_at_ms - (now as i64 - 1)).abs() <= 1, "the kept one (expired a millisecond ago) stays: {}", rows[0].expires_at_ms);
    // The cutoff is an instant, not an age: a sweep dated one millisecond past the kept row's
    // expiry (the drift allowed above) removes it too.
    sessions::prune(&rig.admin, now + 1).await.unwrap();
    assert!(rig.accounts.sessions_of(&rig.name).await.unwrap().is_empty());
    rig.cleanup().await;
}

#[tokio::test]
async fn login_attempts_are_rate_limited_per_ip() {
    let Some(rig) = rig("ratelimit", 400).await else { return };
    for n in 1..=10 {
        let (status, _, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": "nobody-here", "password": "whatever-pass" }))).await;
        assert_eq!((status, body["error"].as_str().unwrap()), (StatusCode::UNAUTHORIZED, "bad_credentials"), "attempt {n}");
    }
    let (status, headers, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": rig.name, "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "the eleventh attempt in a minute is refused");
    assert_eq!(body["error"], "rate_limited");
    assert!(body["retryAfterMs"].as_u64().unwrap() <= 60_000 && body["retryAfterMs"].as_u64().unwrap() > 0);
    assert_eq!(headers.get(header::RETRY_AFTER).unwrap().to_str().unwrap().parse::<u64>().unwrap(), 60);
    rig.advance_ms(60_001);
    assert_eq!(rig.login(PASSWORD).await.0, StatusCode::OK, "the window slides");
    rig.cleanup().await;
}

#[tokio::test]
async fn mutating_routes_need_the_csrf_header_and_the_public_origin() {
    let Some(rig) = rig("csrf", 500).await else { return };
    let body = Some(json!({ "account": rig.name, "password": PASSWORD }));
    let (status, _, body_json) = rig.call("POST", "/api/v0/login", &[], body.clone()).await;
    assert_eq!((status, body_json["error"].as_str().unwrap()), (StatusCode::FORBIDDEN, "csrf_header_missing"));
    let (status, _, body_json) = rig.call("POST", "/api/v0/login", &rig.other("x-drc", "0"), body.clone()).await;
    assert_eq!((status, body_json["error"].as_str().unwrap()), (StatusCode::FORBIDDEN, "csrf_header_missing"));
    let foreign = [("x-drc", "1".to_owned()), ("origin", "http://evil.example".to_owned())];
    let (status, _, body_json) = rig.call("POST", "/api/v0/login", &foreign, body.clone()).await;
    assert_eq!((status, body_json["error"].as_str().unwrap()), (StatusCode::FORBIDDEN, "origin_not_allowed"));
    assert!(body_json["message"].as_str().unwrap().contains("http://127.0.0.1:50590"), "the refusal names the configured origin: {body_json}");
    let same = [("x-drc", "1".to_owned()), ("origin", "http://127.0.0.1:50590".to_owned())];
    assert_eq!(rig.call("POST", "/api/v0/login", &same, body.clone()).await.0, StatusCode::OK);
    // The web client (no client named, or "web") signs in with the password and keeps the
    // cookie, behind the limiter and the lockout; any other client is a bad request (2026-12-05).
    let (status, _, body_json) = rig.call("POST", "/api/v0/login", &same, Some(json!({ "account": rig.name, "password": PASSWORD, "client": "plugin" }))).await;
    assert_eq!((status, body_json["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{body_json}");
    let (status, headers, body_json) = rig.call("POST", "/api/v0/login", &same, Some(json!({ "account": rig.name, "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::OK, "{body_json}");
    assert!(headers.get(header::SET_COOKIE).is_some(), "the web login sets the session cookie");
    assert!(body_json.get("session").is_none(), "the token stays in the HttpOnly cookie: {body_json}");
    assert_eq!(body_json["account"], rig.name, "{body_json}");
    let (status, _, body_json) = rig.call("POST", "/api/v0/login", &same, Some(json!({ "account": rig.name, "password": "wrong password", "client": "web" }))).await;
    assert_eq!((status, body_json["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("bad_credentials")), "{body_json}");
    assert_eq!(rig.account_state("failed_logins").await["failed_logins"], 1, "a wrong web password is counted like any other");
    let (status, _, body_json) = rig.call("POST", "/api/v0/logout", &[], None).await;
    assert_eq!((status, body_json["error"].as_str().unwrap()), (StatusCode::FORBIDDEN, "csrf_header_missing"));

    // Shape: a non-JSON or oversized body is refused without touching the account (the count
    // of the wrong web password above is what it must stay at).
    let counted = rig.account_state("failed_logins").await["failed_logins"].clone();
    let (status, _, body_json) = rig.call("POST", "/api/v0/login", &same, Some(json!({ "account": rig.name }))).await;
    assert_eq!((status, body_json["error"].as_str().unwrap()), (StatusCode::BAD_REQUEST, "invalid_request"));
    let big = "x".repeat(5000);
    let mut request = Request::builder().method("POST").uri("/api/v0/login").header("x-drc", "1").body(Body::from(big)).unwrap();
    request.extensions_mut().insert(ConnectInfo(PEER));
    let response = rig.app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(rig.account_state("failed_logins").await["failed_logins"], counted, "refused before any account work");
    rig.cleanup().await;
}

#[tokio::test]
async fn unknown_accounts_and_wrong_passwords_answer_alike_and_disabled_accounts_are_refused() {
    let Some(rig) = rig("alike", 600).await else { return };
    let (a_status, _, a_body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": format!("{}-nope", rig.name), "password": PASSWORD }))).await;
    let (b_status, _, b_body) = rig.login("wrong password").await;
    assert_eq!((&a_status, &a_body), (&b_status, &b_body), "the same answer for an unknown name and a wrong password");
    assert_eq!(a_body, json!({ "error": "bad_credentials", "message": "Account or password wrong" }));

    let value = rig.login_ok().await;
    rig.accounts.set_disabled(&rig.name, true).await.unwrap();
    let list = rig.accounts.list().await.unwrap();
    let me = list.iter().find(|a| a.name == rig.name).unwrap();
    assert!(me.disabled_at_ms.is_some());
    let (status, _, _body) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&value), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "a disabled account's sessions stop resolving");
    let (status, _, body) = rig.login(PASSWORD).await;
    assert_eq!((status, body["error"].as_str().unwrap()), (StatusCode::FORBIDDEN, "account_disabled"), "the right password of a disabled account is refused as disabled");
    assert!(matches!(rig.accounts.add(&rig.name).await, Err(AccountError::Exists)));
    assert!(matches!(rig.accounts.add("Bad Name").await, Err(AccountError::Invalid(_))));
    rig.accounts.set_disabled(&rig.name, false).await.unwrap();
    let (status, _, _body) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&value), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "a disable revoked the sessions: enabling the account brings none back");
    rig.login_ok().await;
    let short = format!("{}-short", rig.name);
    rig.accounts.add(&short).await.unwrap();
    assert!(matches!(rig.accounts.set_password(&short, "short").await, Err(AccountError::Invalid(_))), "passwords shorter than 12 characters are refused");
    assert!(!rig.accounts.list().await.unwrap().into_iter().find(|a| a.name == short).unwrap().has_password, "an account without a password says so");
    // A passkey-only account (no password): the password path refuses like a wrong password.
    let (status, _, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": short, "password": PASSWORD }))).await;
    assert_eq!((status, body["error"].as_str().unwrap()), (StatusCode::UNAUTHORIZED, "bad_credentials"));
    sqlx::query("DELETE FROM account_invitations WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&short).execute(&rig.admin).await.unwrap();
    sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&short).execute(&rig.admin).await.unwrap();
    rig.accounts.set_disabled(&rig.name, false).await.unwrap();
    assert_eq!(rig.login(PASSWORD).await.0, StatusCode::OK);
    rig.cleanup().await;
}

#[tokio::test]
async fn the_web_app_is_served_with_the_csp_and_nothing_else_is() {
    let Some(rig) = rig("static", 700).await else { return };
    for path in ["/", "/login", "/machines"] {
        let (status, headers, _) = rig.call("GET", path, &[], None).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "text/html; charset=utf-8");
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-cache");
        let csp = headers.get(header::CONTENT_SECURITY_POLICY).unwrap().to_str().unwrap();
        assert!(csp.contains("default-src 'self'") && csp.contains("frame-ancestors 'none'") && csp.contains("connect-src 'self' ws://127.0.0.1:50590 wss://127.0.0.1:50590"), "{csp}");
        assert_eq!(headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
        assert_eq!(headers.get("x-frame-options").unwrap(), "DENY");
    }
    for path in ["/api/", "/assets/", "/assets/nope.js", "/nope.html", "/.env", "/robots.txt"] {
        let (status, headers, _) = rig.call("GET", path, &[], None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(headers.get(header::CONTENT_SECURITY_POLICY).is_none(), "{path}");
    }
    // The favicon of the web app (record `docs/implement/web-favicon-2026-12-08.md`): the .ico at the
    // address every browser asks for, and the SVG the page names beside it; both are files of the
    // built app, revalidated and without the CSP of an HTML answer.
    for (path, mime) in [("/favicon.ico", "image/x-icon"), ("/favicon.svg", "image/svg+xml")] {
        let (status, headers, _) = rig.call("GET", path, &[], None).await;
        if !dsh_remote_hub::web::BUILT {
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: no built app, no favicon");
            continue;
        }
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), mime, "{path}");
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-cache", "{path}");
        assert!(headers.get(header::CONTENT_SECURITY_POLICY).is_none(), "{path}");
    }
    let (status, _, _) = rig.call("POST", "/login", &[], None).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let (status, _, body) = rig.call("GET", "/healthz", &[], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["ok"], true);
    assert_eq!(body["postgres"]["enabled"], true);
    rig.cleanup().await;
}

/// The Hub binary's `account add <name>`, run as the operator runs it against the same PostgreSQL as the
/// rig: it prints the account and its invitation. With empty stdin no password is set, and on
/// the IP origin it says that passkeys are off and that the account still needs its password (R12 of the
/// 2026-12-04 flow review); on a host name passkeys are on and a password piped on stdin is set.
#[tokio::test]
async fn account_add_from_the_command_line_prints_the_invitation() {
    let Some(url) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("skipped: DRC_PG_URL is not set (in-memory Hub)");
        return;
    };
    let admin = sqlx::postgres::PgPoolOptions::new().max_connections(2).connect(&url).await.unwrap();
    let name = format!("cliadd-{}-{}", std::process::id(), nanos() % 1_000_000_000);
    // The command line loads the Hub's key file (2026-12-06): it creates the one named, once,
    // and prints nothing of it.
    let key_file = std::env::temp_dir().join(format!("dsh-remote-hub-test-key-{}-{}", std::process::id(), nanos() % 1_000_000_000));
    assert!(!key_file.exists());
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_dsh-remote-hub"))
        .args(["account", "add", &name])
        .env("DRC_PG_URL", &url)
        .env("DRC_SECRETS_KEY_FILE", &key_file)
        .env("DSH_HUB_PUBLIC_ORIGIN", "http://127.0.0.1:50590")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the Hub binary runs");
    assert!(output.status.success(), "account add {name}: {}", String::from_utf8_lossy(&output.stderr));
    let printed: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("the invitation JSON line: {e}: {}", String::from_utf8_lossy(&output.stdout)));
    assert_eq!(printed["account"]["name"], name, "{printed}");
    // The IP origin: the invitation cannot register a passkey, and the output says what to do instead.
    assert_eq!(printed["passkeys"], false, "{printed}");
    assert_eq!(printed["passwordSet"], false, "{printed}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("passkeys are off on http://127.0.0.1:50590"), "{stderr}");
    assert!(stderr.contains(&format!("account password {name}")), "{stderr}");
    // The key file: created, 32 bytes as base64, readable by its user only, printed nowhere.
    let key = std::fs::read_to_string(&key_file).expect("the key file is created");
    assert_eq!(key.trim().len(), 44, "32 bytes as base64");
    assert!(!String::from_utf8_lossy(&output.stdout).contains(key.trim()) && !stderr.contains(key.trim()), "the key is printed nowhere");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777, 0o600, "readable by its user only");
    }
    // A host name: passkeys are on, and a password piped on stdin is set (never on argv, never printed).
    let named = format!("{name}-h");
    let password = "correct horse battery staple";
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_dsh-remote-hub"))
        .args(["account", "add", &named])
        .env("DRC_PG_URL", &url)
        .env("DRC_SECRETS_KEY_FILE", &key_file)
        .env("DSH_HUB_PUBLIC_ORIGIN", "http://localhost:50590")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the Hub binary runs");
    {
        use std::io::Write as _;
        child.stdin.take().expect("stdin").write_all(format!("{password}
").as_bytes()).expect("the password is written");
    }
    let output = child.wait_with_output().expect("the Hub binary ends");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "account add {named}: {stderr}");
    let printed: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("the invitation JSON line: {e}: {}", String::from_utf8_lossy(&output.stdout)));
    assert_eq!(printed["passkeys"], true, "{printed}");
    assert_eq!(printed["passwordSet"], true, "{printed}");
    assert_eq!(std::fs::read_to_string(&key_file).unwrap(), key, "an existing key file is never rewritten");
    let _ = std::fs::remove_file(&key_file);
    assert!(!stderr.contains("passkeys are off"), "{stderr}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains(password) && !stderr.contains(password), "the password is never printed");
    let hashed: Option<String> = sqlx::query_scalar("SELECT password_hash FROM accounts WHERE name = $1").bind(&named).fetch_one(&admin).await.unwrap();
    assert!(hashed.is_some_and(|hash| hash.starts_with("$argon2id$")), "the piped password is stored as its Argon2id hash");
    for account in [&name, &named] {
        sqlx::query("DELETE FROM account_invitations WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(account).execute(&admin).await.unwrap();
        sqlx::query("DELETE FROM accounts WHERE name = $1").bind(account).execute(&admin).await.unwrap();
    }
}

/// The value of a `Set-Cookie` header (`name=value; ...`).
fn set_cookie_value(headers: &HeaderMap) -> String {
    headers
        .get(header::SET_COOKIE)
        .expect("a Set-Cookie header")
        .to_str()
        .expect("a cookie")
        .split(';')
        .next()
        .expect("the name=value pair")
        .split_once('=')
        .map(|(_, value)| value.to_owned())
        .expect("a value")
}

/// The authenticator code of the rig's clock for `secret`, and a different one.
fn codes(secret: &str, now_ms: u64) -> (String, String) {
    let right = totp::code(secret, now_ms).expect("the secret is base32");
    let wrong = format!("{:06}", (right.parse::<u32>().expect("digits") + 1) % 1_000_000);
    (right, wrong)
}

#[tokio::test]
async fn totp_is_the_second_factor_of_the_password_login() {
    let Some(rig) = rig("totp", 800).await else { return };
    // The routes are the signed-in account's: 401 without the cookie, and the POSTs need the
    // CSRF header and, when sent, the public Origin like every mutating route.
    assert_eq!(rig.call("GET", "/api/v0/totp", &[], None).await.0, StatusCode::UNAUTHORIZED);
    let (status, headers, _) = rig.web_login(None).await;
    assert_eq!(status, StatusCode::OK);
    let cookie = set_cookie_value(&headers);

    let bearer = |extra: &[( &'static str, String)]| {
        let mut headers = vec![(header::COOKIE.as_str(), format!("{}={cookie}", sessions::COOKIE_NAME))];
        headers.extend_from_slice(extra);
        headers
    };
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &bearer(&[]), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("csrf_header_missing")));
    let mut evil = rig.signed(&cookie);
    evil.push(("origin", "http://evil.example".to_owned()));
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &evil, None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("origin_not_allowed")));
    let (status, _, body) = rig.call("POST", "/api/v0/totp/disable", &bearer(&[]), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("csrf_header_missing")), "a bearer of the cookie alone disables nothing");

    // 1. Nothing yet: the status never carries a secret.
    let (status, _, body) = rig.call("GET", "/api/v0/totp", &rig.signed(&cookie), None).await;
    assert_eq!((status, &body), (StatusCode::OK, &json!({ "enabled": false, "pending": false })), "{body}");

    // 2. Setup: a fresh secret and its URI, answered once; from now on pending.
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let secret = body["secret"].as_str().expect("the secret").to_owned();
    assert_eq!(secret.len(), 32, "base32 of 20 bytes: {secret}");
    assert_eq!(body["uri"], format!("otpauth://totp/DSH-Hub:{}?secret={secret}&issuer=DSH-Hub", rig.name), "no algorithm, period or digits: the defaults");
    assert_eq!(body["enabled"], false, "{body}");
    let (_, _, body) = rig.call("GET", "/api/v0/totp", &rig.signed(&cookie), None).await;
    assert_eq!(body, json!({ "enabled": false, "pending": true }), "{body}");
    assert!(body.get("secret").is_none(), "the status never carries the secret: {body}");
    // A pending secret changes nothing at login.
    assert_eq!(rig.web_login(None).await.0, StatusCode::OK, "password only, while pending");

    // 3. Verify: a wrong code is refused and leaves the secret pending; the right one turns
    //    the factor on.
    let (right, wrong) = codes(&secret, rig.now_ms());
    let (status, _, body) = rig.call("POST", "/api/v0/totp/verify", &rig.signed(&cookie), Some(json!({ "code": wrong }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("totp_wrong")), "{body}");
    let (_, _, body) = rig.call("GET", "/api/v0/totp", &rig.signed(&cookie), None).await;
    assert_eq!(body["pending"], true, "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/verify", &rig.signed(&cookie), Some(json!({ "code": "12 456" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("totp_wrong")), "a malformed code is a wrong one: {body}");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/verify", &rig.signed(&cookie), Some(json!({ "code": right }))).await;
    assert_eq!((status, &body), (StatusCode::OK, &json!({ "enabled": true, "pending": false })), "{body}");
    let (_, _, body) = rig.call("GET", "/api/v0/totp", &rig.signed(&cookie), None).await;
    assert_eq!(body, json!({ "enabled": true, "pending": false }), "{body}");
    // The session says so from its next request on (the page needs it before opening a machine).
    let (status, _, body) = rig.call("GET", "/api/v0/whoami", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["totpEnabled"].as_bool()), (StatusCode::OK, Some(true)), "{body}");
    // Setup while on is 409: disable first.
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("totp_enabled")), "{body}");

    // 4. The login: no code is totp_required and counts nothing; a wrong code is totp_wrong
    //    and counts like a wrong password; the right code signs in; the same code again is a
    //    replay; the next step's code passes. The code that turned the factor on is spent (its
    //    step is stored), so the first login uses the next step's code.
    rig.advance_ms(totp::STEP_MS);
    let (right, wrong) = codes(&secret, rig.now_ms());
    let (status, _, body) = rig.web_login(None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("totp_required")), "{body}");
    assert!(body["message"].as_str().unwrap().to_ascii_lowercase().contains("authenticator"), "the message asks for the code: {body}");
    assert_eq!(rig.account_state("failed_logins").await["failed_logins"], 0, "a missing code counts nothing");
    let (status, headers, body) = rig.web_login(Some(&wrong)).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("totp_wrong")), "{body}");
    assert!(headers.get(header::SET_COOKIE).is_none(), "no cookie for a wrong code");
    assert_eq!(rig.account_state("failed_logins").await["failed_logins"], 1, "a wrong code counts like a wrong password");
    let (status, headers, body) = rig.web_login(Some(&right)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(headers.get(header::SET_COOKIE).is_some(), "the session cookie");
    assert!(body.get("session").is_none(), "the token stays in the cookie: {body}");
    let (status, _, body) = rig.web_login(Some(&right)).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("totp_wrong")), "the same code is a replay: {body}");
    assert_eq!(rig.account_state("failed_logins").await["failed_logins"], 1, "and counts afresh (the sign-in before it reset the count)");
    assert_eq!(rig.account_state("totp_last_step").await["totp_last_step"], (rig.now_ms() / totp::STEP_MS) as i64, "the accepted step is stored");
    rig.advance_ms(totp::STEP_MS);
    let (next, _) = codes(&secret, rig.now_ms());
    let (status, _, body) = rig.web_login(Some(&next)).await;
    assert_eq!(status, StatusCode::OK, "the next step's code: {body}");
    assert_eq!(rig.account_state("failed_logins").await["failed_logins"], 0, "a success resets the count");
    // A wrong password is still a wrong password, code or not.
    let (status, _, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": rig.name, "password": "wrong password", "totp": right }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("bad_credentials")), "{body}");

    // 5. Disable (after a fresh proof, R1 of the 2026-12-04 flow review): the password alone
    //    signs in again, and the row holds nothing.
    rig.prove(&cookie, &secret, false).await;
    let (status, _, _) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, body) = rig.call("GET", "/api/v0/totp", &rig.signed(&cookie), None).await;
    assert_eq!(body, json!({ "enabled": false, "pending": false }), "{body}");
    let (_, _, body) = rig.call("GET", "/api/v0/whoami", &rig.signed(&cookie), None).await;
    assert_eq!(body["totpEnabled"], false, "the same session, read again: {body}");
    assert_eq!(rig.account_state("totp_secret, totp_enabled, totp_last_step").await, json!({ "totp_secret": null, "totp_enabled": false, "totp_last_step": null }));
    let (status, headers, _) = rig.web_login(None).await;
    assert_eq!(status, StatusCode::OK, "password only, again");
    assert!(headers.get(header::SET_COOKIE).is_some());
    rig.cleanup().await;
}

/// R1 of the 2026-12-04 flow review (Q1 decided by the owner): a stolen cookie alone must not
/// change the account's factors or issue an invitation, each of which would hand the thief a
/// factor that passes every proof-gated action. Turning two-step sign-in off, setting up an
/// authenticator while a passkey is the only factor, and issuing an invitation each ask for the
/// fresh proof of a factor the account already has (403 `proof_required`): single-use, from the
/// IP that proved; a trusted device does not cover them. An account with no factor sets up its first one, and
/// clears a pending secret, without a proof; setup while two-step sign-in is on stays 409 and
/// spends no proof.
#[tokio::test]
async fn changing_a_factor_or_inviting_needs_a_fresh_proof() {
    let Some(rig) = rig("totp-guard", 1300).await else { return };
    let (status, headers, body) = rig.web_login(None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cookie = set_cookie_value(&headers);
    // No factor yet: the first one is set up, and a pending secret cleared, without a proof.
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, _) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "a pending secret goes without a proof");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let secret = body["secret"].as_str().expect("the secret").to_owned();
    let (status, _, body) = rig.call("POST", "/api/v0/totp/verify", &rig.signed(&cookie), Some(json!({ "code": codes(&secret, rig.now_ms()).0 }))).await;
    assert_eq!((status, body["enabled"].as_bool()), (StatusCode::OK, Some(true)), "{body}");

    // On: turning it off and issuing an invitation each need a proof.
    let (status, _, body) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str(), body["message"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required"), Some("Confirm it is you before turning off two-step sign-in")), "{body}");
    assert_eq!(rig.account_state("totp_enabled").await["totp_enabled"], true, "still on");
    // The account's own invitation link registers a passkey, and this Hub has none (2026-12-06):
    // the route refuses before any proof. The proof it asks for where passkeys are is
    // tests/passkeys.rs'.
    let (status, _, body) = rig.call("POST", "/api/v0/invitations", &rig.signed(&cookie), Some(json!({ "account": rig.name }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("passkeys_unavailable")), "{body}");
    // A trusted device covers no factor change (the owner's Q1: single-use).
    rig.prove(&cookie, &secret, true).await;
    let (status, _, body) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required")), "a trusted device: {body}");
    assert_eq!(rig.account_state("totp_enabled").await["totp_enabled"], true, "still on");
    // Setup while on stays 409 and spends no proof: the proof then turns the factor off. On again
    // (no factor now, so the first one is set up without a proof), the same proof is spent.
    rig.prove(&cookie, &secret, false).await;
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("totp_enabled")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the proof the 409 did not spend: {body}");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let secret = body["secret"].as_str().expect("the new secret").to_owned();
    let (status, _, body) = rig.call("POST", "/api/v0/totp/verify", &rig.signed(&cookie), Some(json!({ "code": codes(&secret, rig.now_ms()).0 }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required")), "the single-use proof was spent: {body}");
    // A proof from one address covers no request from another.
    rig.prove(&cookie, &secret, false).await;
    let (status, _, body) = rig.call_from(PEER2, "POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required")), "{body}");
    let (status, _, _) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the proof from this address turns it off");
    assert_eq!(rig.account_state("totp_enabled").await["totp_enabled"], false);

    // A passkey as the only factor: adding an authenticator needs a proof of it (the passkey's
    // proof itself is exercised in tests/passkeys.rs, which has an authenticator).
    sqlx::query("INSERT INTO passkeys (account_id, credential_id, credential, public_key, algorithm, name) VALUES ($1, decode(md5($2::text), 'hex'), '{}'::jsonb, '{}'::jsonb, 'Ed25519', 'Test key')").bind(rig.account_id().await).bind(&rig.name).execute(&rig.admin).await.expect("a passkey row");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str(), body["message"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required"), Some("Confirm it is you before adding an authenticator")), "{body}");
    assert_eq!(rig.account_state("totp_secret").await["totp_secret"], Value::Null, "no secret was made");
    rig.cleanup().await;
}

/// The owner's rule of 2026-12-03 (19:37, widened at 20:35): a second factor on - two-step
/// sign-in, or a registered passkey - before the account does anything else. With neither,
/// every session of the account is refused 403 `second_factor_required` by the routes that
/// pair, list, invite or administer, and keeps exactly the routes it needs to turn a factor on
/// by itself; with two-step sign-in on, the same routes answer as before - and with it off again
/// but one registered passkey, alike.
#[tokio::test]
async fn a_second_factor_unlocks_the_account_surface() {
    let Some(rig) = rig("totp-lock", 1100).await else { return };
    let (status, headers, body) = rig.web_login(None).await;
    assert_eq!(status, StatusCode::OK, "the login path is unchanged without the factor: {body}");
    let cookie = set_cookie_value(&headers);
    let locked = [
        ("GET", "/api/v0/machines", None),
        ("GET", "/api/v0/passkeys", None),
        ("POST", "/api/v0/invitations", Some(json!({ "account": rig.name }))),
        ("POST", "/api/v0/account/password", Some(json!({ "password": "another long password" }))),
        ("GET", "/api/v0/admin/accounts", None),
        ("POST", "/api/v0/admin/accounts", Some(json!({ "account": "someone-else" }))),
    ];
    for (method, path, body) in locked {
        let (status, response_headers, json) = rig.call(method, path, &rig.signed(&cookie), body).await;
        assert_eq!((status, json["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{method} {path}: {json}");
        assert_eq!(json["message"], "Turn on two-step sign-in or register a passkey first (Sign-in security, /security); machines and account management stay locked until then");
        assert_eq!(response_headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    }
    // The CSRF rule stays first: the same POST without the header is its refusal.
    let (status, _, body) = rig.call("POST", "/api/v0/invitations", &rig.cookie_header(&cookie), Some(json!({ "account": rig.name }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("csrf_header_missing")), "{body}");
    // The routes a locked account keeps: the session, the factor's own page, logout, the login
    // and the passkey sign-in.
    let (status, _, body) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["totpEnabled"].as_bool()), (StatusCode::OK, Some(false)), "{body}");
    let (status, _, body) = rig.call("GET", "/api/v0/totp", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["enabled"].as_bool()), (StatusCode::OK, Some(false)), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/totp/verify", &rig.signed(&cookie), Some(json!({ "code": "000000" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("totp_wrong")), "the factor's own refusals, not the lock: {body}");
    let (status, _, _) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, body) = rig.call("GET", "/api/v0/webauthn/options", &[], None).await;
    assert_ne!(body["error"], "second_factor_required", "the passkey sign-in stays ({status}): {body}");
    let (status, _, body) = rig.call("POST", "/api/v0/webauthn/verify", &rig.csrf(), Some(json!({ "credential": {} }))).await;
    assert_ne!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{body}");
    let (status, _, _) = rig.call("POST", "/api/v0/logout", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "logout stays");
    // A new session; on (a pending secret and its code): the same routes answer.
    let cookie = rig.login_ok().await;
    let account_id = rig.account_id().await;
    let setup = rig.accounts.totp_setup(account_id).await.expect("a pending secret");
    rig.accounts.totp_verify(account_id, &totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32")).await.expect("two-step sign-in on");
    let (status, _, body) = rig.call("GET", "/api/v0/machines", &rig.cookie_header(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, body) = rig.call("GET", "/api/v0/passkeys", &rig.cookie_header(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let signed = rig.signed(&cookie);
    // Turning the factor off asks for a single-use proof (R1 of the 2026-12-04 flow review, the
    // owner's Q1). The account's own invitation link is for a passkey, which this Hub has none
    // of: unlocked, the route's refusal is the Hub's, not the lock's.
    let (status, _, body) = rig.call("POST", "/api/v0/invitations", &signed, Some(json!({ "account": rig.name }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("passkeys_unavailable")), "{body}");
    // The other factor alone unlocks too: two-step sign-in off again and one registered passkey
    // - whoami counts it, and the lock opens for the same session.
    rig.prove(&cookie, &setup.secret, false).await;
    let (status, _, _) = rig.call("POST", "/api/v0/totp/disable", &signed, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, body) = rig.call("GET", "/api/v0/machines", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "locked again with the factor off: {body}");
    sqlx::query("INSERT INTO passkeys (account_id, credential_id, credential, public_key, algorithm, name) VALUES ($1, decode(md5($2::text), 'hex'), '{}'::jsonb, '{}'::jsonb, 'Ed25519', 'Test key')").bind(account_id).bind(&rig.name).execute(&rig.admin).await.expect("a passkey row");
    let (status, _, body) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["totpEnabled"].as_bool(), body["passkeys"].as_i64(), body["secondFactorOn"].as_bool()), (StatusCode::OK, Some(false), Some(1), Some(true)), "{body}");
    let (status, _, body) = rig.call("GET", "/api/v0/machines", &rig.cookie_header(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "a passkey alone unlocks: {body}");
    // The invitation route is unlocked too (its refusal is the Hub's lack of passkeys, not the
    // lock's; the passkey proof it asks where passkeys are is tests/passkeys.rs', with a real
    // authenticator - this row is a stand-in that cannot sign).
    let (status, _, body) = rig.call("POST", "/api/v0/invitations", &signed, Some(json!({ "account": rig.name }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("passkeys_unavailable")), "unlocked: not the lock's refusal: {body}");
    rig.cleanup().await;
}

/// The fresh proof (2026-12-03, the owner's design review of 20:05, refined at 20:45):
/// `POST /api/v0/prove` with a code of the enabled secret records, for this session and from
/// this IP, that a second factor was proved - single-use by default (sixty seconds, whoami
/// reports nothing), or a trusted device (`remember: true`: seven days, whoami answers when it ends,
/// null from another address or after the window). The code is spent like a login's: a used
/// step's code again is 401 `totp_wrong` and counts on the lock ladder, the fifth failure
/// locks. With the factor off a code is 400 `totp_off` and counts nothing; without any factor
/// the route is locked like the rest of the account's surface.
#[tokio::test]
async fn a_fresh_code_proves_a_second_factor_and_a_replayed_one_counts_on_the_ladder() {
    let Some(rig) = rig("totp-prove", 1200).await else { return };
    let (status, headers, body) = rig.web_login(None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cookie = set_cookie_value(&headers);
    // Off: the CSRF rule first, then the lock (403 second_factor_required).
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &rig.cookie_header(&cookie), Some(json!({ "code": "000000" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("csrf_header_missing")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &rig.signed(&cookie), Some(json!({ "code": "000000" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{body}");
    // On (a pending secret verified with the code of the clock's step): no proof yet, and the
    // page learns both factors' state.
    let account_id = rig.account_id().await;
    let setup = rig.accounts.totp_setup(account_id).await.expect("a pending secret");
    rig.accounts.totp_verify(account_id, &totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32")).await.expect("two-step sign-in on");
    let (status, _, body) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["rememberedProofUntil"].clone(), body["totpEnabled"].as_bool(), body["passkeys"].as_i64(), body["secondFactorOn"].as_bool()), (StatusCode::OK, Value::Null, Some(true), Some(0), Some(true)), "{body}");
    // One factor at a time, and a boolean to remember: anything else is 400.
    for body in [json!({}), json!({ "remember": true }), json!({ "code": "123456", "remember": "yes" })] {
        let (status, _, body) = rig.call("POST", "/api/v0/prove", &rig.signed(&cookie), Some(body)).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{body}");
    }
    // The next step's code proves, single-use by default: 200 with the time, the sixty seconds
    // and the factor, never cached; whoami reports a single-use proof to no one.
    rig.advance_ms(totp::STEP_MS);
    let code = totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32");
    let (status, response_headers, body) = rig.call("POST", "/api/v0/prove", &rig.signed(&cookie), Some(json!({ "code": code }))).await;
    assert_eq!((status, body["provedAt"].as_u64(), body["validForMs"].as_u64(), body["remember"].as_bool(), body["factor"].as_str()), (StatusCode::OK, Some(rig.now_ms()), Some(60_000), Some(false), Some("totp")), "{body}");
    assert_eq!(response_headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let (status, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, whoami["rememberedProofUntil"].clone(), whoami["totpEnabled"].as_bool()), (StatusCode::OK, Value::Null, Some(true)), "{whoami}");
    // A trusted device: seven days, and whoami answers when it ends - from this address only.
    rig.advance_ms(totp::STEP_MS);
    let code = totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32");
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &rig.signed(&cookie), Some(json!({ "code": code, "remember": true }))).await;
    assert_eq!((status, body["validForMs"].as_u64(), body["remember"].as_bool()), (StatusCode::OK, Some(dsh_remote_hub::proofs::TRUSTED_WINDOW_MS), Some(true)), "{body}");
    let (status, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, whoami["rememberedProofUntil"].as_u64()), (StatusCode::OK, Some(rig.now_ms() + dsh_remote_hub::proofs::TRUSTED_WINDOW_MS)), "{whoami}");
    let (_, _, whoami) = rig.call_from(PEER2, "GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!(whoami["rememberedProofUntil"], Value::Null, "from another address: {whoami}");
    // With the factor off a code proves nothing: 400 totp_off, counted nowhere. Only an
    // account with a passkey reaches that answer - with no factor at all the lock comes first -
    // so one is registered before the factor goes off.
    sqlx::query("INSERT INTO passkeys (account_id, credential_id, credential, public_key, algorithm, name) VALUES ($1, decode(md5($2::text), 'hex'), '{}'::jsonb, '{}'::jsonb, 'Ed25519', 'Test key')").bind(account_id).bind(&rig.name).execute(&rig.admin).await.expect("a passkey row");
    let (status, _, _) = rig.call("POST", "/api/v0/totp/disable", &rig.signed(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    rig.advance_ms(totp::STEP_MS);
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &rig.signed(&cookie), Some(json!({ "code": totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32") }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::BAD_REQUEST, Some("totp_off")), "{body}");
    assert_eq!(rig.account_state("failed_logins").await["failed_logins"], 0, "counted nowhere");
    rig.advance_ms(totp::STEP_MS);
    let setup = rig.accounts.totp_setup(account_id).await.expect("a pending secret again");
    rig.accounts.totp_verify(account_id, &totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32")).await.expect("two-step sign-in on again");
    // A used step's code again is a replay: 401 totp_wrong, counted like a wrong password; a
    // wrong code alike; the fifth failure locks.
    rig.advance_ms(totp::STEP_MS);
    let used = totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32");
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &rig.signed(&cookie), Some(json!({ "code": used }))).await;
    assert_eq!(status, StatusCode::OK, "the step's first use proves: {body}");
    for n in 1..=4 {
        let wrong = if n == 1 { used.clone() } else { "000000".to_owned() };
        let (status, _, body) = rig.call("POST", "/api/v0/prove", &rig.signed(&cookie), Some(json!({ "code": wrong }))).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("totp_wrong")), "failure {n}: {body}");
        assert_eq!(rig.account_state("failed_logins").await["failed_logins"], n, "counted like a wrong password");
    }
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &rig.signed(&cookie), Some(json!({ "code": "000000" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::LOCKED, Some("locked")), "the fifth failure locks: {body}");
    // Seven days later the trust is gone (whoami is no login, the lock does not reach it), and the
    // session it carried on is signed in still: the trust's end and the regular twelve hours.
    rig.advance_ms(dsh_remote_hub::proofs::TRUSTED_WINDOW_MS);
    let (status, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, whoami["rememberedProofUntil"].clone(), whoami["sessionExpiresAt"].as_u64().unwrap() - rig.now_ms()), (StatusCode::OK, Value::Null, 12 * 3600_000 - 3 * totp::STEP_MS), "{whoami}");
    rig.cleanup().await;
}

/// The Sessions card (2026-12-16, owner decision; `docs/implement/hub-trusted-device-2026-12-16.md`):
/// the account lists its live sessions - each with the browser, the address of the sign-in, the
/// latest address and the times - and ends another of them with no proof: the browser that held
/// it is signed out at once, and the audit trail has the record. Its own session is not ended
/// there (409 `current_session`: signing out is its way out); the session of another account and
/// an unknown id are 404 `not_found` alike; a malformed id is 400. A sign-in records its address,
/// a request moves the latest one, and a trusted device is listed with its end and the longer
/// life it gives its session.
#[tokio::test]
async fn an_account_lists_its_sessions_and_ends_another_of_them() {
    let Some(rig) = rig("own-sessions", 1500).await else { return };
    let (status, headers, body) = rig.web_login(None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cookie = set_cookie_value(&headers);
    let signed_in = rig.now_ms();
    // The route is behind the second-factor lock, like the account's other data.
    let (status, _, body) = rig.call("GET", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{body}");
    let account_id = rig.account_id().await;
    let setup = rig.accounts.totp_setup(account_id).await.expect("a pending secret");
    rig.accounts.totp_verify(account_id, &totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32")).await.expect("two-step sign-in on");
    // One session: this browser's, with the address of the sign-in. The latest address starts as
    // that one and follows the requests, a minute after the last touch at the soonest.
    let (status, list_headers, body) = rig.call("GET", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    let current = body["current"].as_str().expect("the id of this session").to_owned();
    assert_eq!(current.len(), 64, "the id is the hex of the token hash");
    assert_eq!(list_headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let row = &body["sessions"][0];
    assert_eq!((status, body["sessions"].as_array().map(Vec::len), row["id"].clone(), row["client"].clone(), row["signInIp"].clone(), row["lastIp"].clone(), row["trustedUntilMs"].clone(), row["expiresAtMs"].as_u64(), row["revokedAtMs"].clone()),
        (StatusCode::OK, Some(1), Value::String(current.clone()), Value::Null, Value::String("192.0.2.1".to_owned()), Value::String("192.0.2.1".to_owned()), Value::Null, Some(signed_in + 12 * 3600_000), Value::Null), "{body}");
    assert!(row["createdAtMs"].as_i64().is_some() && row["lastSeenAtMs"].as_i64().is_some(), "the times are there: {body}");
    // A second sign-in from another address (the code of the next step), naming its browser: its
    // own row, and `current` still names the browser that asks.
    rig.advance_ms(totp::STEP_MS);
    let code = totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32");
    let agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0.0.0 Safari/537.36";
    let (status, headers, body) = rig.call_from(PEER2, "POST", "/api/v0/login", &[rig.csrf(), vec![("user-agent", agent.to_owned())]].concat(), Some(json!({ "account": rig.name, "password": PASSWORD, "totp": code }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let other = set_cookie_value(&headers);
    let other_signed_in = rig.now_ms();
    let (status, _, body) = rig.call("GET", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["sessions"].as_array().map(Vec::len), body["current"].as_str()), (StatusCode::OK, Some(2), Some(current.as_str())), "{body}");
    let other_id = body["sessions"].as_array().expect("the rows").iter().find(|row| row["id"].as_str() != Some(current.as_str())).expect("the other session")["id"].as_str().expect("its id").to_owned();
    let row = |body: &Value, id: &str| body["sessions"].as_array().expect("the rows").iter().find(|row| row["id"] == Value::String(id.to_owned())).expect("a listed session").clone();
    let second = row(&body, &other_id);
    assert_eq!((second["signInIp"].clone(), second["lastIp"].clone(), second["client"].clone(), second["expiresAtMs"].as_u64()), (Value::String("192.0.2.2".to_owned()), Value::String("192.0.2.2".to_owned()), Value::String(agent.to_owned()), Some(other_signed_in + 12 * 3600_000)), "{second}");
    // A request of that session from another address moves its latest address (the touch comes a
    // minute after the last at the soonest).
    sqlx::query("UPDATE account_sessions SET last_seen_at = now() - interval '2 minutes' WHERE token_hash = decode($1, 'hex')").bind(&other_id).execute(&rig.admin).await.expect("the last touch is old");
    let (status, _, _) = rig.call_from(PEER, "GET", "/api/v0/whoami", &rig.cookie_header(&other), None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, body) = rig.call("GET", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    assert_eq!(row(&body, &other_id)["lastIp"], Value::String("192.0.2.1".to_owned()), "{body}");
    // This browser asks to trust its device: its row says until when, from its address, and its
    // session lives until the trust's end and the regular twelve hours more.
    rig.prove(&cookie, &setup.secret, true).await;
    let trusted_at = rig.now_ms();
    let (_, _, body) = rig.call("GET", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    let first = row(&body, &current);
    assert_eq!((first["trustedUntilMs"].as_u64(), first["lastIp"].clone(), first["expiresAtMs"].as_u64(), row(&body, &other_id)["trustedUntilMs"].clone()), (Some(trusted_at + dsh_remote_hub::proofs::TRUSTED_WINDOW_MS), Value::String("192.0.2.1".to_owned()), Some(trusted_at + dsh_remote_hub::proofs::TRUSTED_WINDOW_MS + 12 * 3600_000), Value::Null), "{body}");
    // Without the CSRF header the rule comes first; a malformed id is 400; this browser's own
    // session is not ended here; and no proof is asked for any of it.
    let path = format!("/api/v0/account/sessions/{other_id}");
    let (status, _, body) = rig.call("DELETE", &path, &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("csrf_header_missing")), "{body}");
    let (status, _, body) = rig.call("DELETE", "/api/v0/account/sessions/zz", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{body}");
    let (status, _, body) = rig.call("DELETE", &format!("/api/v0/account/sessions/{current}"), &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("current_session")), "{body}");
    // The session of another account is not this account's to end: 404, like an unknown id, and
    // that browser is signed in still.
    let foreign = format!("{}-foreign", rig.name);
    rig.accounts.add(&foreign).await.expect("another account");
    rig.accounts.set_password(&foreign, PASSWORD).await.expect("its password");
    let (status, headers, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": foreign, "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let foreign_cookie = set_cookie_value(&headers);
    let foreign_id: String = sqlx::query_scalar("SELECT encode(token_hash, 'hex') FROM account_sessions WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&foreign).fetch_one(&rig.admin).await.unwrap();
    for id in [foreign_id.clone(), "0".repeat(64)] {
        let (status, _, body) = rig.call("DELETE", &format!("/api/v0/account/sessions/{id}"), &rig.signed(&cookie), None).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")), "{id}: {body}");
    }
    let (status, _, _) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&foreign_cookie), None).await;
    assert_eq!(status, StatusCode::OK, "the other account's session lives");
    // The other session ends: 204, and its browser is signed out at once; the list no longer has
    // it, a second end is 404, and the audit trail names it by the prefix of its token hash.
    let (status, headers, body) = rig.call("DELETE", &path, &rig.signed(&cookie), None).await;
    assert_eq!((status, body.clone(), headers.get(header::CACHE_CONTROL).and_then(|value| value.to_str().ok())), (StatusCode::NO_CONTENT, Value::Null, Some("no-store")), "{body}");
    let (status, _, body) = rig.call_from(PEER2, "GET", "/api/v0/whoami", &rig.cookie_header(&other), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("bad_credentials")), "signed out at once: {body}");
    let (status, _, body) = rig.call("GET", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["sessions"].as_array().map(Vec::len)), (StatusCode::OK, Some(1)), "{body}");
    let (status, _, body) = rig.call("DELETE", &path, &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")), "{body}");
    // A session whose twelve hours ran out is ended already, its row only waiting for the pruning:
    // 404 alike, and nothing is recorded for it.
    rig.advance_ms(13 * 3600_000);
    let (status, _, body) = rig.call("DELETE", &format!("/api/v0/account/sessions/{foreign_id}"), &rig.signed(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")), "{body}");
    let (status, _, _) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&foreign_cookie), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "its twelve hours are over");
    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE kind = 'session.revoked' AND actor_account_id = $1 AND subject_account_id = $1 AND detail->>'session' = $2").bind(account_id).bind(&other_id[..16]).fetch_one(&rig.admin).await.unwrap();
    assert_eq!(recorded, 1, "one record, naming the session by its prefix");
    for table in ["audit_events", "account_sessions"] {
        sqlx::query(&format!("DELETE FROM {table} WHERE {} = (SELECT id FROM accounts WHERE name = $1)", if table == "audit_events" { "actor_account_id" } else { "account_id" })).bind(&foreign).execute(&rig.admin).await.unwrap();
    }
    sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&foreign).execute(&rig.admin).await.unwrap();
    rig.cleanup().await;
}

/**
 * The one button of the Sessions card for the rest of them (2026-12-16, later the same day):
 * `DELETE /api/v0/account/sessions` ends every other live session of the account at once, the
 * asking one staying. `{ ended }` counts them, the audit trail has a record for each, and the
 * browsers that held them are signed out at once. Without the CSRF header the rule comes first;
 * with no other session it ends nothing and answers 0.
 */
#[tokio::test]
async fn an_account_ends_its_other_sessions_at_once() {
    let Some(rig) = rig("own-sessions-others", 1500).await else { return };
    let (status, headers, body) = rig.web_login(None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cookie = set_cookie_value(&headers);
    let account_id = rig.account_id().await;
    let setup = rig.accounts.totp_setup(account_id).await.expect("a pending secret");
    rig.accounts.totp_verify(account_id, &totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32")).await.expect("two-step sign-in on");
    // Two more sign-ins, each with the code of its own step and from its own address.
    let mut others = Vec::new();
    for peer in [PEER2, PEER] {
        rig.advance_ms(totp::STEP_MS);
        let code = totp::code(&setup.secret, rig.now_ms()).expect("the secret is base32");
        let (status, headers, body) = rig.call_from(peer, "POST", "/api/v0/login", &[rig.csrf(), vec![("user-agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0.0.0 Safari/537.36".to_owned())]].concat(), Some(json!({ "account": rig.name, "password": PASSWORD, "totp": code }))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        others.push(set_cookie_value(&headers));
    }
    let (status, _, body) = rig.call("GET", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["sessions"].as_array().map(Vec::len)), (StatusCode::OK, Some(3)), "{body}");
    let (status, _, body) = rig.call("DELETE", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("csrf_header_missing")), "{body}");
    let (status, headers, body) = rig.call("DELETE", "/api/v0/account/sessions", &rig.signed(&cookie), None).await;
    assert_eq!((status, body["ended"].as_u64(), headers.get(header::CACHE_CONTROL).and_then(|value| value.to_str().ok())), (StatusCode::OK, Some(2), Some("no-store")), "{body}");
    for other in &others {
        let (status, _, body) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(other), None).await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("bad_credentials")), "signed out at once: {body}");
    }
    let (status, _, _) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "the asking session stays");
    let (_, _, body) = rig.call("GET", "/api/v0/account/sessions", &rig.cookie_header(&cookie), None).await;
    assert_eq!(body["sessions"].as_array().map(Vec::len), Some(1), "{body}");
    let (_, _, body) = rig.call("DELETE", "/api/v0/account/sessions", &rig.signed(&cookie), None).await;
    assert_eq!(body["ended"].as_u64(), Some(0), "nothing is left to end: {body}");
    let recorded: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE kind = 'session.revoked' AND actor_account_id = $1 AND detail->>'allOthers' = 'true'").bind(account_id).fetch_one(&rig.admin).await.unwrap();
    assert_eq!(recorded, 2, "one record for each ended session");
    rig.cleanup().await;
}
/// The Hub command line's `account totp <name>` over the store: the state of the factor and
/// nothing of the secret (the owner's decision of 2026-12-06), and `--clear`, the reset. The
/// column holds the sealed secret only: a database alone has nothing that verifies a code, a
/// store with another key opens no secret (the sign-in is refused, not waved through), a store
/// without a key neither seals nor opens one, and what an earlier Hub left in clear is sealed
/// once.
#[tokio::test]
async fn the_command_line_s_totp_commands_see_the_state_and_never_the_secret() {
    let Some(rig) = rig("totp-store", 1000).await else { return };
    assert_eq!(rig.accounts.totp_status_of("nobody-signed-in-here").await.unwrap_err(), AccountError::NotFound);
    assert_eq!(rig.accounts.totp_status_of(&rig.name).await.unwrap(), dsh_remote_hub::accounts::TotpStatus { enabled: false, pending: false });
    // The account sets a secret up (the web's route): the column keeps it sealed.
    let setup = rig.accounts.totp_setup(rig.account_id().await).await.expect("a pending secret");
    assert_eq!(setup.secret.len(), 32);
    assert_eq!(setup.uri, format!("otpauth://totp/DSH-Hub:{}?secret={}&issuer=DSH-Hub", rig.name, setup.secret));
    let stored: String = sqlx::query_scalar("SELECT totp_secret FROM accounts WHERE id = $1").bind(rig.account_id().await).fetch_one(&rig.admin).await.unwrap();
    assert!(stored.starts_with("v1."), "{stored}");
    assert!(!stored.contains(&setup.secret), "the secret is not in the database");
    assert_eq!(rig.accounts.totp_status_of(&rig.name).await.unwrap(), dsh_remote_hub::accounts::TotpStatus { enabled: false, pending: true });
    // A wrong code is refused and leaves it pending; the right one turns the factor on.
    let (right, wrong) = codes(&setup.secret, rig.now_ms());
    assert_eq!(rig.accounts.totp_verify(rig.account_id().await, &wrong).await.unwrap_err(), AccountError::TotpWrong);
    assert_eq!(rig.accounts.totp_verify(rig.account_id().await, &right).await.unwrap(), dsh_remote_hub::accounts::TotpStatus { enabled: true, pending: false });
    assert_eq!(rig.accounts.totp_verify(rig.account_id().await, &right).await.unwrap_err(), AccountError::TotpEnabled, "already on");
    assert_eq!(rig.accounts.totp_status_of(&rig.name).await.unwrap(), dsh_remote_hub::accounts::TotpStatus { enabled: true, pending: false });
    // Another key opens nothing: the sign-in with the right password and the right code is
    // refused, a proof with the right code too, and the start's count names the row as one this
    // key does not open. The state stays readable: it is what an administrator needs to see, to
    // reset the factor.
    let wrong_key = || dsh_remote_hub::sealed::Sealer::new(&[9; dsh_remote_hub::sealed::KEY_BYTES]);
    let other = Accounts::new(rig.accounts.pool().clone(), PasswordPolicy::TEST, Arc::new(|| 0)).with_secrets(wrong_key());
    let on = dsh_remote_hub::accounts::TotpStatus { enabled: true, pending: false };
    assert_eq!(other.totp_status_of(&rig.name).await.unwrap(), on, "the state needs no secret");
    assert!(matches!(other.totp_prove(PEER.ip(), rig.account_id().await, &right).await, Err(AccountError::Database(_))), "a proof is refused");
    assert!(matches!(other.login(PEER.ip(), &rig.name, PASSWORD, Some(&right), false, None).await, Err(AccountError::Database(_))), "the sign-in is refused");
    assert_eq!(dsh_remote_hub::sealed::survey(rig.accounts.pool(), &wrong_key(), Some(rig.account_id().await)).await.unwrap(), dsh_remote_hub::sealed::Survey { sealed: 1, unopenable: 1 }, "the start counts the row");
    assert_eq!(dsh_remote_hub::sealed::survey(rig.accounts.pool(), &test_key(), Some(rig.account_id().await)).await.unwrap(), dsh_remote_hub::sealed::Survey { sealed: 1, unopenable: 0 }, "under the right key");
    // A store without a key neither seals nor opens one; the state is still told.
    let bare = Accounts::new(rig.accounts.pool().clone(), PasswordPolicy::TEST, Arc::new(|| 0));
    assert!(matches!(bare.totp_setup(rig.account_id().await).await, Err(AccountError::Database(_))));
    assert_eq!(bare.totp_status(rig.account_id().await).await.unwrap(), on);
    // --clear forgets the secret and the step; a code without a pending secret is refused.
    assert_eq!(rig.accounts.totp_disable_for(&rig.name).await.unwrap(), dsh_remote_hub::accounts::TotpStatus { enabled: false, pending: false });
    assert_eq!(rig.accounts.totp_verify(rig.account_id().await, &right).await.unwrap_err(), AccountError::Invalid("No secret is waiting: set one up first".to_owned()));
    assert_eq!(rig.account_state("totp_secret, totp_enabled, totp_last_step").await, json!({ "totp_secret": null, "totp_enabled": false, "totp_last_step": null }));
    // What a Hub before 2026-12-06 left in clear is sealed at start, once.
    let legacy = "JBSWY3DPEHPK3PXP";
    sqlx::query("UPDATE accounts SET totp_secret = $2 WHERE id = $1").bind(rig.account_id().await).bind(legacy).execute(&rig.admin).await.unwrap();
    assert_eq!(dsh_remote_hub::sealed::seal_clear_totp(rig.accounts.pool(), &test_key(), Some(rig.account_id().await)).await.unwrap(), 1);
    assert_eq!(dsh_remote_hub::sealed::seal_clear_totp(rig.accounts.pool(), &test_key(), Some(rig.account_id().await)).await.unwrap(), 0, "once");
    let sealed: String = sqlx::query_scalar("SELECT totp_secret FROM accounts WHERE id = $1").bind(rig.account_id().await).fetch_one(&rig.admin).await.unwrap();
    assert!(sealed.starts_with("v1.") && !sealed.contains(legacy), "{sealed}");
    assert_eq!(rig.accounts.totp_status_of(&rig.name).await.unwrap().pending, true, "the legacy secret is the pending one");
    let (code, _) = codes(legacy, rig.now_ms());
    assert!(rig.accounts.totp_verify(rig.account_id().await, &code).await.expect("the legacy secret still verifies").enabled);
    rig.cleanup().await;
}

/// A login that read the account before a password change committed gets no session (2026-12-05,
/// a finding of the independent review: the login read the row, checked the old password, and
/// inserted its session after the change had ended the account's sessions). Every credential
/// change bumps `credential_epoch` in its transaction, and the session's insert re-reads it under
/// a share lock of the row: the login waits for the change and is refused like a wrong password.
#[tokio::test]
async fn a_login_that_read_the_account_before_a_credential_change_gets_no_session() {
    let Some(rig) = rig("epoch", 1400).await else { return };
    let epoch = || async { sqlx::query_scalar::<_, i64>("SELECT credential_epoch FROM accounts WHERE name = $1").bind(&rig.name).fetch_one(&rig.admin).await.unwrap() };
    let before = epoch().await;
    // A credential change that has written the account row and not committed yet ...
    let mut change = rig.admin.begin().await.unwrap();
    let changer: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut *change).await.unwrap();
    sqlx::query("UPDATE accounts SET credential_epoch = credential_epoch + 1 WHERE name = $1").bind(&rig.name).execute(&mut *change).await.unwrap();
    // ... and a login with the password still committed: it reads the old row and waits on it.
    let (accounts, name) = (rig.accounts.clone(), rig.name.clone());
    let login = tokio::spawn(async move { accounts.login(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 77)), &name, PASSWORD, None, false, None).await });
    let waiting = async {
        while sqlx::query_scalar::<_, i64>("SELECT count(*) FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid))").bind(changer).fetch_one(&rig.admin).await.unwrap() == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), waiting).await.expect("the login waits for the change");
    change.commit().await.unwrap();
    let refused = login.await.expect("the login task");
    assert!(matches!(refused, Err(AccountError::BadCredentials)), "{:?}", refused.map(|login| login.account));
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM account_sessions WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&rig.name).fetch_one(&rig.admin).await.unwrap();
    assert_eq!(sessions, 0, "no session was written");
    // Nothing stays locked: the next login reads the new row and signs in; a password set
    // bumps the epoch again.
    assert_eq!(rig.login(PASSWORD).await.0, StatusCode::OK);
    rig.accounts.set_password(&rig.name, PASSWORD).await.unwrap();
    assert_eq!(epoch().await, before + 2);
    // A disable moves it too; enabling the account again does not.
    rig.accounts.set_disabled(&rig.name, true).await.unwrap();
    rig.accounts.set_disabled(&rig.name, false).await.unwrap();
    assert_eq!(epoch().await, before + 3);
    rig.cleanup().await;
}
