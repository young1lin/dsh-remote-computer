//! Administrators (2026-12-05, docs/implement/hub-admin-2026-12-05.md) against real PostgreSQL,
//! run only when DRC_PG_URL is set (environment or ../../.env). Each test migrates a schema of
//! its own (the connection's `search_path`), so "the first account" is the first account that
//! test creates whatever the shared database holds, and drops the schema at the end.
//!
//! Covered: the first account is an administrator and the next ones are not, also when several
//! are created at once; the last administrator can be neither unmade nor deleted; a member is
//! refused every administrator route (403 `admin_required`); an administrator lists the
//! accounts, creates one (with a password and an invitation link, a password one on this IP origin), overwrites another's password (its sessions end), resets its second factor,
//! issues an invitation, makes it an administrator or not, and deletes it with the machines only
//! it reaches while a shared machine stays; each change asks for a single-use proof and refuses
//! the administrator's own account (409 `own_account`) and an unknown one (404
//! `account_not_found`) before spending it; the command line's `account admin` and `account
//! delete`. What an invitation does is its issuer's choice (2026-12-06): a password link on
//! this IP origin, a passkey one refused before the proof. Not covered here: the tunnels a
//! deletion closes on a running Hub (the store's half,
//! the rows, is).
//!
//! The audit trail (2026-12-06, docs/implement/hub-audit-2026-12-06.md): the web's sign-ins,
//! invitations and account changes and the command line's changes are recorded with who did
//! them and from where; an administrator reads every record, a member its own only; an access
//! that ended is recorded once per end; the retention prunes; no secret reaches the table.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use dsh_remote_hub::{
    accounts::{AccountError, Accounts, PasswordPolicy},
    allowlist,
    audit::{self, kind, Actor, Event},
    conn::ConnConfig,
    dotenv,
    hub::Hub,
    machine_grants,
    router::{router, AppState, PublicOrigin, CSRF_HEADER, CSRF_VALUE},
    sessions,
    store::Store,
    totp,
};
use serde_json::{json, Value};
use sqlx::postgres::{PgPool, PgPoolOptions};
use tower::ServiceExt;

/// The key the test stores seal authenticator secrets under: one key for every store of a
/// test, as a Hub and its command line share one key file.
fn test_key() -> dsh_remote_hub::sealed::Sealer {
    dsh_remote_hub::sealed::Sealer::new(&[7; dsh_remote_hub::sealed::KEY_BYTES])
}

/// A key file for one run of the Hub binary (2026-12-06): a path that does not exist yet; the
/// binary creates it.
fn key_file(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("dsh-remote-hub-test-key-{tag}-{}-{}", std::process::id(), nanos()))
}

const PASSWORD: &str = "correct horse battery staple";
const NEW_PASSWORD: &str = "another correct horse battery";
const ORIGIN: &str = "http://127.0.0.1:50590";
const PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 31)), 40000);
const PROOF_MESSAGE: &str = "Confirm it is you before changing an account";

struct Rig {
    app: Router,
    accounts: Arc<Accounts>,
    /// A pool on the test's schema.
    db: PgPool,
    /// A pool on the database's default schema: creates and drops the test's.
    base: PgPool,
    schema: String,
    /// DRC_PG_URL scoped to the test's schema, for the Hub binary.
    url: String,
    now: Arc<AtomicU64>,
    /// The authenticator secret of each account with two-step sign-in on.
    secrets: Mutex<HashMap<String, String>>,
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
}

/// A Hub over a fresh schema of the database (migrated on connect) with the cheap test policy,
/// a controllable clock and the IP origin (no passkeys); `None` (after a note) when DRC_PG_URL
/// is unset. `tag` is lowercase letters and digits: it names the schema.
async fn rig(tag: &str) -> Option<Rig> {
    let Some(url) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("skipped: DRC_PG_URL is not set (in-memory Hub)");
        return None;
    };
    let base = PgPoolOptions::new().max_connections(2).connect(&url).await.expect("connect");
    let schema = format!("drc_admin_{tag}_{}_{}", std::process::id(), nanos() % 1_000_000_000);
    sqlx::query(&format!("CREATE SCHEMA {schema}")).execute(&base).await.expect("create the test's schema");
    let separator = if url.contains('?') { '&' } else { '?' };
    let scoped = format!("{url}{separator}options=-c%20search_path%3D{schema}");
    let store = Store::connect(&scoped).await.expect("connect + migrate the schema");
    let pool = store.pool().expect("a connected store has a pool").clone();
    let db = PgPoolOptions::new().max_connections(2).connect(&scoped).await.expect("connect to the schema");
    let now = Arc::new(AtomicU64::new(1_700_000_000_000));
    let clock = {
        let now = now.clone();
        Arc::new(move || now.load(Ordering::SeqCst)) as dsh_remote_hub::hub::Clock
    };
    let hub = Arc::new(Hub::with_clock_and_store(clock.clone(), store));
    let accounts = Arc::new(Accounts::new(pool, PasswordPolicy::TEST, clock).with_secrets(test_key()));
    accounts.end_sessions_through(hub.clone());
    let state = AppState { hub, conn: ConnConfig::default(), origin: PublicOrigin::parse(ORIGIN).unwrap(), accounts: Some(accounts.clone()), tunnel: dsh_remote_hub::tunnel::TunnelState::default() };
    let app = router(state);
    Some(Rig { app, accounts, db, base, schema, url: scoped, now, secrets: Mutex::new(HashMap::new()) })
}

impl Rig {
    fn now_ms(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }

    /// A request of the web client: the Host, the CSRF header and, when given, the session
    /// cookie.
    async fn call(&self, method: &str, uri: &str, cookie: Option<&str>, body: Option<Value>) -> (StatusCode, HeaderMap, Value) {
        let mut builder = Request::builder().method(method).uri(uri).header("host", "127.0.0.1:50590").header(CSRF_HEADER, CSRF_VALUE);
        if let Some(cookie) = cookie {
            builder = builder.header(header::COOKIE, format!("{}={cookie}", sessions::COOKIE_NAME));
        }
        let body = body.as_ref().map(|v| v.to_string()).unwrap_or_default();
        let mut request = builder.body(Body::from(body)).expect("a plain request");
        request.extensions_mut().insert(ConnectInfo(PEER));
        let response = self.app.clone().oneshot(request).await.expect("the router answers");
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1 << 20).await.expect("a bounded body");
        (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Create the account `name`, with `password` when given.
    async fn account(&self, name: &str, password: Option<&str>) -> dsh_remote_hub::accounts::AccountSummary {
        let created = self.accounts.add(name).await.expect("add the account").account;
        match password {
            Some(password) => self.accounts.set_password(name, password).await.expect("set the password"),
            None => created,
        }
    }

    async fn id(&self, name: &str) -> i64 {
        sqlx::query_scalar("SELECT id FROM accounts WHERE name = $1").bind(name).fetch_one(&self.db).await.unwrap()
    }

    /// Two-step sign-in on for `name`: a pending secret verified with the code of the clock's step.
    async fn factor_on(&self, name: &str) {
        let id = self.id(name).await;
        let setup = self.accounts.totp_setup(id).await.expect("a pending secret");
        self.accounts.totp_verify(id, &totp::code(&setup.secret, self.now_ms()).expect("the secret is base32")).await.expect("two-step sign-in on");
        self.secrets.lock().unwrap().insert(name.to_owned(), setup.secret);
    }

    /// The web login of `name` with `password`, with the code of the next step when two-step
    /// sign-in is on (the clock moves one step first, so no code is replayed); the answer and
    /// the session cookie, if any.
    async fn login(&self, name: &str, password: &str) -> (StatusCode, Value, Option<String>) {
        self.now.fetch_add(totp::STEP_MS, Ordering::SeqCst);
        let mut body = json!({ "account": name, "password": password });
        if let Some(secret) = self.secrets.lock().unwrap().get(name) {
            body["totp"] = json!(totp::code(secret, self.now_ms()).expect("the secret is base32"));
        }
        let (status, headers, body) = self.call("POST", "/api/v0/login", None, Some(body)).await;
        let cookie = headers.get(header::SET_COOKIE).and_then(|value| value.to_str().ok()).and_then(|value| value.split(';').next()).and_then(|pair| pair.split_once('=')).map(|(_, value)| value.to_owned());
        (status, body, cookie)
    }

    /// The session cookie of a successful login.
    async fn signed_in(&self, name: &str, password: &str) -> String {
        let (status, body, cookie) = self.login(name, password).await;
        assert_eq!(status, StatusCode::OK, "the login of {name}: {body}");
        cookie.expect("the session cookie")
    }

    /// A proof of `name`'s authenticator for the session `cookie` (single-use unless `remember`,
    /// which trusts the device),
    /// with the code of the next step.
    async fn prove(&self, name: &str, cookie: &str, remember: bool) {
        self.now.fetch_add(totp::STEP_MS, Ordering::SeqCst);
        let secret = self.secrets.lock().unwrap().get(name).cloned().expect("two-step sign-in is on");
        let body = json!({ "code": totp::code(&secret, self.now_ms()).expect("the secret is base32"), "remember": remember });
        let (status, _, body) = self.call("POST", "/api/v0/prove", Some(cookie), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the proof: {body}");
    }

    async fn whoami(&self, cookie: &str) -> (StatusCode, Value) {
        let (status, _, body) = self.call("GET", "/api/v0/whoami", Some(cookie), None).await;
        (status, body)
    }

    /// The accounts of the administrators' list: name, administrator, machines only it reaches.
    async fn listed(&self, cookie: &str) -> Vec<(String, bool, Value)> {
        let (status, headers, body) = self.call("GET", "/api/v0/admin/accounts", Some(cookie), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
        body["accounts"].as_array().expect("the accounts").iter().map(|a| (a["name"].as_str().unwrap().to_owned(), a["admin"].as_bool().unwrap(), a["machines"].clone())).collect()
    }

    async fn cleanup(self) {
        self.db.close().await;
        sqlx::query(&format!("DROP SCHEMA {} CASCADE", self.schema)).execute(&self.base).await.expect("drop the test's schema");
    }
}

fn error(body: &Value) -> Option<&str> {
    body["error"].as_str()
}

/// Every invitation row of an account, live, used or ended.
async fn issued_invitations(rig: &Rig, account_id: i64) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM account_invitations WHERE account_id = $1").bind(account_id).fetch_one(&rig.db).await.unwrap()
}

/// The invitations of an account that could still register a passkey at the rig's clock.
async fn live_invitations(rig: &Rig, account_id: i64) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM account_invitations WHERE account_id = $1 AND used_at IS NULL AND expires_at > to_timestamp($2::double precision / 1000.0)")
        .bind(account_id)
        .bind(rig.now_ms() as i64)
        .fetch_one(&rig.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_first_account_is_the_administrator_and_the_last_one_stays() {
    let Some(rig) = rig("first").await else { return };
    assert!(rig.account("first", None).await.admin, "the first account of an empty Hub administers it");
    assert!(!rig.account("second", Some(PASSWORD)).await.admin, "the next one does not");
    // The last administrator can be neither unmade nor deleted.
    assert_eq!(rig.accounts.set_admin("first", false).await.unwrap_err(), AccountError::LastAdmin);
    assert_eq!(rig.accounts.delete("first").await.unwrap_err(), AccountError::LastAdmin);
    assert_eq!(rig.accounts.set_admin("nobody", true).await.unwrap_err(), AccountError::NotFound);
    assert_eq!(rig.accounts.delete("nobody").await.unwrap_err(), AccountError::NotFound);
    // With a second administrator the first may step down, and then the second is the last.
    assert!(rig.accounts.set_admin("second", true).await.unwrap().admin);
    assert!(!rig.accounts.set_admin("first", false).await.unwrap().admin);
    assert_eq!(rig.accounts.set_admin("second", false).await.unwrap_err(), AccountError::LastAdmin);
    assert_eq!(rig.accounts.delete("second").await.unwrap_err(), AccountError::LastAdmin);
    let flags: Vec<(String, bool)> = sqlx::query_as("SELECT name, is_admin FROM accounts ORDER BY id").fetch_all(&rig.db).await.unwrap();
    assert_eq!(flags, [("first".to_owned(), false), ("second".to_owned(), true)]);
    // whoami says so, even before a second factor (the page needs it to show the Users link).
    let cookie = rig.signed_in("second", PASSWORD).await;
    let (status, me) = rig.whoami(&cookie).await;
    assert_eq!((status, me["admin"].as_bool(), me["passkeysAvailable"].as_bool()), (StatusCode::OK, Some(true), Some(false)), "{me}");
    // A disabled administrator still counts: disabling is not unmaking.
    rig.accounts.set_disabled("second", true).await.unwrap();
    assert_eq!(rig.accounts.set_admin("second", false).await.unwrap_err(), AccountError::LastAdmin);
    rig.cleanup().await;
}

#[tokio::test]
async fn accounts_created_at_once_on_an_empty_hub_make_one_administrator() {
    let Some(rig) = rig("race").await else { return };
    let names: Vec<String> = (0..6).map(|n| format!("racer-{n}")).collect();
    let created = futures_util::future::join_all(names.iter().map(|name| rig.accounts.add(name))).await;
    assert!(created.iter().all(Result::is_ok), "{created:?}");
    let admins: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts WHERE is_admin").fetch_one(&rig.db).await.unwrap();
    assert_eq!(admins, 1, "exactly one of the accounts created at once is the first");
    rig.cleanup().await;
}

#[tokio::test]
async fn an_administrator_manages_the_accounts_on_the_web() {
    let Some(rig) = rig("web").await else { return };
    rig.account("boss", Some(PASSWORD)).await;
    rig.account("member", Some(PASSWORD)).await;
    rig.factor_on("boss").await;
    rig.factor_on("member").await;
    let boss = rig.signed_in("boss", PASSWORD).await;
    let mut member = rig.signed_in("member", PASSWORD).await;
    let (_, me) = rig.whoami(&member).await;
    assert_eq!(me["admin"], false, "{me}");

    // A member is refused every administrator route, before its body or its target; no
    // session is 401.
    let routes = [
        ("GET", "/api/v0/admin/accounts", None),
        ("POST", "/api/v0/admin/accounts", Some(json!({ "account": "newcomer" }))),
        ("POST", "/api/v0/admin/accounts/boss/password", Some(json!({ "password": NEW_PASSWORD }))),
        ("POST", "/api/v0/admin/accounts/boss/second-factor/reset", Some(json!({}))),
        ("POST", "/api/v0/admin/accounts/boss/invitation", Some(json!({}))),
        ("POST", "/api/v0/admin/accounts/member/admin", Some(json!({ "admin": true }))),
        ("POST", "/api/v0/admin/accounts/boss/disabled", Some(json!({ "disabled": true }))),
        ("POST", "/api/v0/admin/accounts/boss/delete", Some(json!({}))),
    ];
    for (method, path, body) in routes.clone() {
        let (status, _, answer) = rig.call(method, path, Some(&member), body).await;
        assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("admin_required")), "{method} {path}: {answer}");
    }
    for (method, path, body) in routes {
        let (status, _, answer) = rig.call(method, path, None, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}: {answer}");
    }

    // The list: every account, the administrator first (by id), with the machines only it
    // reaches; no secret of any kind.
    let (status, _, list) = rig.call("GET", "/api/v0/admin/accounts", Some(&boss), None).await;
    assert_eq!((status, list["passkeysAvailable"].as_bool()), (StatusCode::OK, Some(false)), "{list}");
    let first = &list["accounts"][0];
    assert_eq!((first["name"].as_str(), first["admin"].as_bool(), first["totpEnabled"].as_bool(), first["hasPassword"].as_bool()), (Some("boss"), Some(true), Some(true), Some(true)), "{list}");
    assert!(first.get("password_hash").is_none() && !list.to_string().contains("$argon2id$"), "{list}");
    assert_eq!(rig.listed(&boss).await, [("boss".to_owned(), true, json!([])), ("member".to_owned(), false, json!([]))]);

    // Creating an account: the refusals of the request come before the proof and spend none.
    let create = |body: Value| rig.call("POST", "/api/v0/admin/accounts", Some(&boss), Some(body));
    let (status, _, answer) = create(json!({ "account": "Bad Name" })).await;
    assert_eq!((status, error(&answer)), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{answer}");
    let (status, _, answer) = create(json!({ "account": "newcomer", "password": "short" })).await;
    assert_eq!((status, error(&answer)), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{answer}");
    let (status, _, answer) = create(json!({ "account": "member" })).await;
    assert_eq!((status, error(&answer)), (StatusCode::CONFLICT, Some("account_exists")), "{answer}");
    let (status, _, answer) = create(json!({ "account": "newcomer", "password": NEW_PASSWORD })).await;
    assert_eq!((status, error(&answer), answer["message"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required"), Some(PROOF_MESSAGE)), "{answer}");
    // A trusted device does not cover an account change: it asks for a single-use one.
    rig.prove("boss", &boss, true).await;
    let (status, _, answer) = create(json!({ "account": "newcomer", "password": NEW_PASSWORD })).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("proof_required")), "a trusted device: {answer}");
    rig.prove("boss", &boss, false).await;
    let (status, headers, created) = create(json!({ "account": "newcomer", "password": NEW_PASSWORD })).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let account = &created["account"];
    assert_eq!((account["name"].as_str(), account["admin"].as_bool(), account["hasPassword"].as_bool(), account["totpEnabled"].as_bool(), account["machines"].clone()), (Some("newcomer"), Some(false), Some(true), Some(false), json!([])), "{created}");
    let url = created["invitation"]["url"].as_str().expect("the invitation URL");
    assert!(url.starts_with(&format!("{ORIGIN}/register#invitation=")) && url.ends_with("&account=newcomer"), "{url}");
    assert!(created["invitation"]["expiresAt"].as_u64().is_some_and(|at| at > rig.now_ms()), "{created}");
    assert_eq!(created["invitation"]["method"], "password", "on a Hub without passkeys the link is a password one");
    let by: Option<String> = sqlx::query_scalar("SELECT created_by FROM account_invitations WHERE account_id = $1").bind(rig.id("newcomer").await).fetch_one(&rig.db).await.unwrap();
    assert_eq!(by, Some(format!("account:{}", rig.id("boss").await)), "the invitation names the administrator who issued it");
    let (status, _, answer) = create(json!({ "account": "another" })).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("proof_required")), "the proof was spent: {answer}");
    // The new account signs in with its password and stays locked until it has a factor.
    let newcomer = rig.signed_in("newcomer", NEW_PASSWORD).await;
    let (status, _, answer) = rig.call("GET", "/api/v0/machines", Some(&newcomer), None).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{answer}");

    // The administrator's own account and an unknown one are refused before the proof: the one
    // proof below survives them all and overwrites the member's password.
    rig.prove("boss", &boss, false).await;
    for (path, body) in [
        ("/api/v0/admin/accounts/boss/password", json!({ "password": NEW_PASSWORD })),
        ("/api/v0/admin/accounts/boss/second-factor/reset", json!({})),
        ("/api/v0/admin/accounts/boss/invitation", json!({})),
        ("/api/v0/admin/accounts/boss/admin", json!({ "admin": false })),
        ("/api/v0/admin/accounts/boss/disabled", json!({ "disabled": true })),
        ("/api/v0/admin/accounts/boss/delete", json!({})),
    ] {
        let (status, _, answer) = rig.call("POST", path, Some(&boss), Some(body.clone())).await;
        assert_eq!((status, error(&answer)), (StatusCode::CONFLICT, Some("own_account")), "{path}: {answer}");
        let ghost = path.replace("/boss/", "/ghost/");
        let (status, _, answer) = rig.call("POST", &ghost, Some(&boss), Some(body)).await;
        assert_eq!((status, error(&answer)), (StatusCode::NOT_FOUND, Some("account_not_found")), "{ghost}: {answer}");
    }
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/password", Some(&boss), Some(json!({ "password": NEW_PASSWORD }))).await;
    assert_eq!((status, answer["account"]["name"].as_str()), (StatusCode::OK, Some("member")), "{answer}");
    // The member's sessions ended; the old password signs in no more, the new one does.
    assert_eq!(rig.whoami(&member).await.0, StatusCode::UNAUTHORIZED, "the member's session ended");
    let (status, answer, _) = rig.login("member", PASSWORD).await;
    assert_eq!((status, error(&answer)), (StatusCode::UNAUTHORIZED, Some("bad_credentials")), "{answer}");
    member = rig.signed_in("member", NEW_PASSWORD).await;
    assert_eq!(rig.whoami(&boss).await.0, StatusCode::OK, "the administrator's own session stays");

    // Reset the member's second factor: two-step sign-in off with its secret gone, the passkeys
    // gone, the sessions ended; the password alone signs in, and the account is locked again.
    sqlx::query("INSERT INTO passkeys (account_id, credential_id, credential, public_key, algorithm, name) VALUES ($1, decode(md5('member'), 'hex'), '{}'::jsonb, '{}'::jsonb, 'Ed25519', 'Test key')").bind(rig.id("member").await).execute(&rig.db).await.expect("a passkey row");
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/second-factor/reset", Some(&boss), Some(json!({}))).await;
    assert_eq!((status, answer["account"]["totpEnabled"].as_bool(), answer["account"]["passkeys"].as_i64()), (StatusCode::OK, Some(false), Some(0)), "{answer}");
    let secret: Option<String> = sqlx::query_scalar("SELECT totp_secret FROM accounts WHERE name = 'member'").fetch_one(&rig.db).await.unwrap();
    assert_eq!(secret, None);
    assert_eq!(rig.whoami(&member).await.0, StatusCode::UNAUTHORIZED, "the member's session ended");
    rig.secrets.lock().unwrap().remove("member");
    member = rig.signed_in("member", NEW_PASSWORD).await;
    let (status, _, answer) = rig.call("GET", "/api/v0/machines", Some(&member), None).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{answer}");

    // A fresh invitation for the member.
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/invitation", Some(&boss), Some(json!({}))).await;
    assert_eq!((status, answer["account"].as_str()), (StatusCode::OK, Some("member")), "{answer}");
    assert!(answer["url"].as_str().is_some_and(|url| url.starts_with(&format!("{ORIGIN}/register#invitation="))), "{answer}");
    assert_eq!(answer["method"], "password", "{answer}");

    // Disable the member: its session ends, its live invitations die (their rows stay), and it
    // cannot sign in. A new invitation is refused before the proof, on the web and on the
    // command line. Enabled again, it signs in.
    let member_id = rig.id("member").await;
    let issued_before = issued_invitations(&rig, member_id).await;
    assert_eq!(live_invitations(&rig, member_id).await, 2, "the creation's and the fresh one");
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/disabled", Some(&boss), Some(json!({ "disabled": "yes" }))).await;
    assert_eq!((status, error(&answer)), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{answer}");
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/disabled", Some(&boss), Some(json!({ "disabled": true }))).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("proof_required")), "{answer}");
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/disabled", Some(&boss), Some(json!({ "disabled": true }))).await;
    assert_eq!((status, answer["account"]["disabledAtMs"].is_i64()), (StatusCode::OK, true), "{answer}");
    assert_eq!(rig.whoami(&member).await.0, StatusCode::UNAUTHORIZED, "the member's session ended");
    assert_eq!(live_invitations(&rig, member_id).await, 0, "its live invitations ended");
    assert_eq!(issued_invitations(&rig, member_id).await, issued_before, "their rows stay");
    let (status, answer, _) = rig.login("member", NEW_PASSWORD).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("account_disabled")), "{answer}");
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/invitation", Some(&boss), Some(json!({}))).await;
    assert_eq!((status, error(&answer)), (StatusCode::CONFLICT, Some("account_disabled")), "{answer}");
    assert_eq!(rig.accounts.invite("member", "test").await.err().map(|e| e.code()), Some("account_disabled"), "the command line's invite too");
    assert_eq!((live_invitations(&rig, member_id).await, issued_invitations(&rig, member_id).await), (0, issued_before), "nothing issued");
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/disabled", Some(&boss), Some(json!({ "disabled": false }))).await;
    assert_eq!((status, answer["account"]["disabledAtMs"].is_null()), (StatusCode::OK, true), "the proof the refused invitation did not spend: {answer}");
    assert_eq!(rig.whoami(&member).await.0, StatusCode::UNAUTHORIZED, "enabling brings no ended session back");
    member = rig.signed_in("member", NEW_PASSWORD).await;

    // Administrator or not: a malformed flag is refused before the proof; an administrator
    // without a factor is locked like any account.
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/admin", Some(&boss), Some(json!({ "admin": "yes" }))).await;
    assert_eq!((status, error(&answer)), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{answer}");
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/admin", Some(&boss), Some(json!({ "admin": true }))).await;
    assert_eq!((status, answer["account"]["admin"].as_bool()), (StatusCode::OK, Some(true)), "{answer}");
    let (_, me) = rig.whoami(&newcomer).await;
    assert_eq!(me["admin"], true, "read with the session: {me}");
    let (status, _, answer) = rig.call("GET", "/api/v0/admin/accounts", Some(&newcomer), None).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{answer}");
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/admin", Some(&boss), Some(json!({ "admin": false }))).await;
    assert_eq!((status, answer["account"]["admin"].as_bool()), (StatusCode::OK, Some(false)), "{answer}");

    // Delete: a machine only the member reaches goes with it; one it shares stays with the
    // administrator.
    let (member_id, boss_id) = (rig.id("member").await, rig.id("boss").await);
    allowlist::allow(&rig.db, "member-laptop", &[7; 32], "Member's laptop", Some("member")).await.expect("the member's machine");
    machine_grants::grant(&rig.db, "member-laptop", member_id, Some("test"), None).await.expect("the member's access");
    allowlist::allow(&rig.db, "shared-box", &[8; 32], "Shared box", Some("boss")).await.expect("a shared machine");
    machine_grants::grant(&rig.db, "shared-box", member_id, Some("test"), None).await.expect("the member's access");
    machine_grants::grant(&rig.db, "shared-box", boss_id, Some("test"), None).await.expect("the administrator's access");
    let laptop = json!([{ "machineId": "member-laptop", "label": "Member's laptop" }]);
    let listed = rig.listed(&boss).await;
    assert_eq!(listed.iter().find(|(name, _, _)| name == "member").map(|(_, _, machines)| machines.clone()), Some(laptop.clone()), "what deleting the member removes: {listed:?}");
    assert_eq!(listed.iter().find(|(name, _, _)| name == "boss").map(|(_, _, machines)| machines.clone()), Some(json!([])), "the shared machine is the administrator's too");
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/delete", Some(&boss), Some(json!({}))).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("proof_required")), "{answer}");
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/member/delete", Some(&boss), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, json!({ "deleted": "member", "machinesRemoved": laptop, "sessionsEnded": 1 }));
    assert_eq!(rig.whoami(&member).await.0, StatusCode::UNAUTHORIZED, "the member's session ended with it");
    let (status, answer, _) = rig.login("member", NEW_PASSWORD).await;
    assert_eq!((status, error(&answer)), (StatusCode::UNAUTHORIZED, Some("bad_credentials")), "{answer}");
    let rows: Vec<String> = sqlx::query_scalar("SELECT device_id FROM device_allowlist ORDER BY device_id").fetch_all(&rig.db).await.unwrap();
    assert_eq!(rows, ["shared-box"], "the member's machine left the allowlist, the shared one stayed");
    let grants: Vec<(String, i64)> = sqlx::query_as("SELECT machine_id, account_id FROM machine_grants ORDER BY machine_id").fetch_all(&rig.db).await.unwrap();
    assert_eq!(grants, [("shared-box".to_owned(), boss_id)], "only the administrator's access is left");
    for table in ["account_sessions", "passkeys", "account_invitations"] {
        let left: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table} WHERE account_id = $1")).bind(member_id).fetch_one(&rig.db).await.unwrap();
        assert_eq!(left, 0, "{table}");
    }
    assert_eq!(rig.listed(&boss).await, [("boss".to_owned(), true, json!([{ "machineId": "shared-box", "label": "Shared box" }])), ("newcomer".to_owned(), false, json!([]))]);
    rig.cleanup().await;
}

/// The issuer chooses what an invitation does (2026-12-06). This Hub is reached at an IP address,
/// so an invitation is a password one unless a passkey is asked for, which is refused before the
/// proof; the person sets the password at the link, once, and signs in with it; a link sets no
/// other account's password; a second link replaces the first password. The command line's word
/// chooses too. Not covered here: a passkey invitation where passkeys are on
/// (crates/hub/tests/passkeys.rs).
#[tokio::test]
async fn an_administrator_chooses_what_an_invitation_does() {
    let Some(rig) = rig("invitemethod").await else { return };
    rig.account("boss", Some(PASSWORD)).await;
    rig.factor_on("boss").await;
    let boss = rig.signed_in("boss", PASSWORD).await;
    rig.prove("boss", &boss, false).await;
    let token = |invitation: &Value| invitation["url"].as_str().expect("the link").split("invitation=").nth(1).and_then(|rest| rest.split('&').next()).unwrap().to_owned();
    let set = |account: &str, invitation: &str, password: &str| json!({ "account": account, "invitation": invitation, "password": password });

    // A passkey asked for on a Hub without them: refused before the proof, which stays.
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts", Some(&boss), Some(json!({ "account": "newcomer", "invitation": "passkey" }))).await;
    assert_eq!((status, error(&answer)), (StatusCode::SERVICE_UNAVAILABLE, Some("passkeys_unavailable")), "{answer}");
    assert!(!rig.accounts.summary_of("newcomer").await.is_ok(), "nothing was created");
    // The same proof creates the account with a password link.
    let (status, _, created) = rig.call("POST", "/api/v0/admin/accounts", Some(&boss), Some(json!({ "account": "newcomer", "invitation": "password" }))).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!((created["invitation"]["method"].as_str(), created["account"]["hasPassword"].as_bool()), (Some("password"), Some(false)), "{created}");
    let newcomer = rig.id("newcomer").await;
    let link = token(&created["invitation"]);

    // The page that opens the link is told what it does, until when; with another account's
    // name the link sets nothing.
    let look = |account: &str, invitation: &str| json!({ "account": account, "invitation": invitation });
    let (status, headers, live) = rig.call("POST", "/api/v0/invitation", None, Some(look("newcomer", &link))).await;
    assert_eq!((status, live["method"].as_str(), live["expiresAt"].as_u64()), (StatusCode::OK, Some("password"), created["invitation"]["expiresAt"].as_u64()), "{live}");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let (status, _, answer) = rig.call("POST", "/api/v0/invitation/password", None, Some(set("boss", &link, NEW_PASSWORD))).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{answer}");
    // An unknown account answers like a dead link, on both routes: nothing tells which names exist.
    let (status, _, answer) = rig.call("POST", "/api/v0/invitation", None, Some(look("nobody-here", &link))).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{answer}");
    let (status, _, answer) = rig.call("POST", "/api/v0/invitation/password", None, Some(set("nobody-here", &link, NEW_PASSWORD))).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{answer}");

    // The person sets the password at the link; it answers once; the password signs in.
    let (status, _, answer) = rig.call("POST", "/api/v0/invitation/password", None, Some(set("newcomer", &link, NEW_PASSWORD))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    assert_eq!((issued_invitations(&rig, newcomer).await, live_invitations(&rig, newcomer).await), (1, 0), "used, its row kept");
    let (status, _, answer) = rig.call("POST", "/api/v0/invitation/password", None, Some(set("newcomer", &link, PASSWORD))).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{answer}");
    let (status, body, _) = rig.login("newcomer", NEW_PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The account's own link is for a passkey, which this Hub has none of: refused before the
    // proof. The same proof then meets an unknown word (a usage error that spends none), a passkey
    // asked for an existing account (refused likewise) and a password link, which it issues.
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/invitations", Some(&boss), Some(json!({ "account": "boss" }))).await;
    assert_eq!((status, error(&answer)), (StatusCode::SERVICE_UNAVAILABLE, Some("passkeys_unavailable")), "{answer}");
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/invitation", Some(&boss), Some(json!({ "method": "passcode" }))).await;
    assert_eq!((status, error(&answer)), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{answer}");
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/invitation", Some(&boss), Some(json!({ "method": "passkey" }))).await;
    assert_eq!((status, error(&answer)), (StatusCode::SERVICE_UNAVAILABLE, Some("passkeys_unavailable")), "{answer}");
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/invitation", Some(&boss), Some(json!({ "method": "password" }))).await;
    assert_eq!((status, answer["method"].as_str()), (StatusCode::OK, Some("password")), "{answer}");
    let second = token(&answer);

    // The second link replaces the password and ends the account's sessions: one opened before
    // is dead after, and the first password is gone.
    let (status, body, signed_before) = rig.login("newcomer", NEW_PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let before = signed_before.expect("a session cookie");
    let (status, _, answer) = rig.call("POST", "/api/v0/invitation/password", None, Some(set("newcomer", &second, PASSWORD))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    let (status, body) = rig.whoami(&before).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the session of the old password ended: {body}");
    let (status, body, _) = rig.login("newcomer", NEW_PASSWORD).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the first password is gone: {body}");
    let (status, body, _) = rig.login("newcomer", PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A disabled account's link is dead, and stays dead after the account is enabled again.
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/invitation", Some(&boss), Some(json!({ "method": "password" }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let third = token(&answer);
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/disabled", Some(&boss), Some(json!({ "disabled": true }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, _, answer) = rig.call("POST", "/api/v0/invitation", None, Some(look("newcomer", &third))).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{answer}");
    rig.prove("boss", &boss, false).await;
    let (status, _, answer) = rig.call("POST", "/api/v0/admin/accounts/newcomer/disabled", Some(&boss), Some(json!({ "disabled": false }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, _, answer) = rig.call("POST", "/api/v0/invitation", None, Some(look("newcomer", &third))).await;
    assert_eq!((status, error(&answer)), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "the link did not come back: {answer}");

    // The audit trail: each link issued with its method, each use a password set by invitation
    // (a look-up, a refusal and a disable write nothing here).
    let recorded: Vec<(String, Value)> = sqlx::query_as("SELECT kind, detail FROM audit_events WHERE subject_account_id = $1 AND kind IN ('invitation.issued', 'invitation.used', 'account.password_changed') ORDER BY at, id")
        .bind(newcomer)
        .fetch_all(&rig.db)
        .await
        .unwrap();
    let seen: Vec<(&str, Option<&str>)> = recorded.iter().map(|(kind, detail)| (kind.as_str(), detail["method"].as_str().or(detail["by"].as_str()))).collect();
    assert_eq!(
        seen,
        [
            ("invitation.issued", Some("password")),
            ("invitation.used", Some("password")),
            ("account.password_changed", Some("invitation")),
            ("invitation.issued", Some("password")),
            ("invitation.used", Some("password")),
            ("account.password_changed", Some("invitation")),
            ("invitation.issued", Some("password")),
        ],
        "{recorded:?}"
    );

    // The command line's word: a password link is printed with its method; a passkey is refused
    // (exit 2) on this origin and an unknown word is a usage error; without the word the link is
    // a password one too, and the operator is told what to do with it.
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_dsh-remote-hub"))
            .args(args)
            .env("DRC_PG_URL", &rig.url)
            .env("DRC_SECRETS_KEY_FILE", key_file("admin"))
            .env("DSH_HUB_PUBLIC_ORIGIN", ORIGIN)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("the Hub binary runs")
    };
    let output = run(&["account", "invite", "newcomer", "password"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let printed: Value = serde_json::from_slice(&output.stdout).expect("the invitation as JSON");
    assert_eq!((printed["invitation"]["method"].as_str(), printed["invitation"]["url"].as_str().is_some_and(|url| url.starts_with(&format!("{ORIGIN}/register#invitation=")))), (Some("password"), true), "{printed}");
    let output = run(&["account", "invite", "newcomer", "passkey"]);
    assert_eq!(output.status.code(), Some(2), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stderr).contains("password"), "the way out is named: {}", String::from_utf8_lossy(&output.stderr));
    assert!(!run(&["account", "invite", "newcomer", "passcode"]).status.success(), "the method is passkey or password");
    let output = run(&["account", "add", "friend", "password"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let printed: Value = serde_json::from_slice(&output.stdout).expect("the account as JSON");
    assert_eq!((printed["invitation"]["method"].as_str(), printed["passwordSet"].as_bool()), (Some("password"), Some(false)), "{printed}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("hand friend the invitation link"), "{}", String::from_utf8_lossy(&output.stderr));
    let output = run(&["account", "add", "neighbour"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let printed: Value = serde_json::from_slice(&output.stdout).expect("the account as JSON");
    assert_eq!(printed["invitation"]["method"], "password", "without the word: the one this Hub can use");
    rig.cleanup().await;
}

/// The Hub binary's `account admin <name> [--off]` and `account delete <name>` on the same
/// store, with the same last-administrator rule (exit code 2 and the message).
#[tokio::test]
async fn the_command_line_makes_an_administrator_and_deletes_an_account() {
    let Some(rig) = rig("cli").await else { return };
    rig.account("owner", None).await;
    rig.account("helper", None).await;
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_dsh-remote-hub"))
            .args(args)
            .env("DRC_PG_URL", &rig.url)
            .env("DRC_SECRETS_KEY_FILE", key_file("admin"))
            .env("DSH_HUB_PUBLIC_ORIGIN", ORIGIN)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("the Hub binary runs")
    };
    let output = run(&["account", "admin", "owner", "--off"]);
    assert_eq!(output.status.code(), Some(2), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stderr).contains("last administrator"), "{}", String::from_utf8_lossy(&output.stderr));
    let output = run(&["account", "admin", "helper"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let printed: Value = serde_json::from_slice(&output.stdout).expect("the account as JSON");
    assert_eq!((printed["name"].as_str(), printed["admin"].as_bool()), (Some("helper"), Some(true)), "{printed}");
    let output = run(&["account", "admin", "owner", "--off"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let output = run(&["account", "delete", "helper"]);
    assert_eq!(output.status.code(), Some(2), "the last administrator: {}", String::from_utf8_lossy(&output.stderr));
    let output = run(&["account", "delete", "owner"]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let printed: Value = serde_json::from_slice(&output.stdout).expect("the deletion as JSON");
    assert_eq!((printed["deleted"].as_str(), printed["machinesRemoved"].clone(), printed["sessionsEnded"].as_u64()), (Some("owner"), json!([]), Some(0)), "{printed}");
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM accounts ORDER BY id").fetch_all(&rig.db).await.unwrap();
    assert_eq!(names, ["helper"]);
    let output = run(&["account", "delete", "nobody"]);
    assert_eq!(output.status.code(), Some(2), "{}", String::from_utf8_lossy(&output.stderr));
    // The audit trail holds the three changes, by the command line; the refusals wrote nothing.
    type Recorded = (String, String, Option<i64>, Option<String>, Value);
    let recorded: Vec<Recorded> = sqlx::query_as("SELECT kind, actor_kind, actor_account_id, subject_name, detail FROM audit_events ORDER BY id").fetch_all(&rig.db).await.unwrap();
    let expected: Vec<Recorded> = vec![
        ("account.admin".into(), "command_line".into(), None, Some("helper".into()), json!({ "admin": true })),
        ("account.admin".into(), "command_line".into(), None, Some("owner".into()), json!({ "admin": false })),
        ("account.deleted".into(), "command_line".into(), None, Some("owner".into()), json!({ "machinesRemoved": [], "sessionsEnded": 0 })),
    ];
    assert_eq!(recorded, expected);
    rig.cleanup().await;
}

/// The kind, actor kind, actor, subject and address of every audit record, oldest first.
async fn audit_rows(rig: &Rig) -> Vec<(String, String, Option<i64>, Option<i64>, Option<String>)> {
    sqlx::query_as("SELECT kind, actor_kind, actor_account_id, subject_account_id, ip FROM audit_events ORDER BY at, id").fetch_all(&rig.db).await.unwrap()
}

/// The kinds of a page of the activity API, newest first.
fn kinds_of(page: &Value) -> Vec<String> {
    page["events"].as_array().expect("the events").iter().map(|event| event["kind"].as_str().unwrap().to_owned()).collect()
}

#[tokio::test]
async fn the_audit_trail_records_and_each_account_reads_its_own() {
    let Some(rig) = rig("audit").await else { return };
    for name in ["boss", "member", "other"] {
        rig.account(name, Some(PASSWORD)).await;
        rig.factor_on(name).await;
    }
    let (boss_id, member_id, other_id) = (rig.id("boss").await, rig.id("member").await, rig.id("other").await);
    let ip = Some(PEER.ip().to_string());

    // A wrong password for a known account, and one for a name nobody has: refused, by a visitor.
    // The first step of a two-step sign-in (no code yet) is not a refusal worth a record.
    assert_eq!(rig.login("member", "a wrong password entirely").await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(rig.login("ghost-typed-name", PASSWORD).await.0, StatusCode::UNAUTHORIZED);
    let (status, _, body) = rig.call("POST", "/api/v0/login", None, Some(json!({ "account": "member", "password": PASSWORD }))).await;
    assert_eq!((status, error(&body)), (StatusCode::UNAUTHORIZED, Some("totp_required")));
    let boss = rig.signed_in("boss", PASSWORD).await;
    let member = rig.signed_in("member", PASSWORD).await;
    let other = rig.signed_in("other", PASSWORD).await;

    // An administrator's invitation for the member, the other account disabled and enabled.
    rig.prove("boss", &boss, false).await;
    let (status, _, body) = rig.call("POST", "/api/v0/admin/accounts/member/invitation", Some(&boss), Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for disabled in [true, false] {
        rig.prove("boss", &boss, false).await;
        let (status, _, body) = rig.call("POST", "/api/v0/admin/accounts/other/disabled", Some(&boss), Some(json!({ "disabled": disabled }))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, _) = rig.whoami(&other).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the disable ended the session");
    let other = rig.signed_in("other", PASSWORD).await;
    // The member's own link is for a passkey, which this Hub has none of: refused before the
    // proof, and nothing is recorded. A password link from the administrator, which the member
    // uses at the link with no session: two records by the account, from its address, and the
    // session it had is ended; it signs in again with the new password (2026-12-06).
    let (status, _, body) = rig.call("POST", "/api/v0/invitations", Some(&member), Some(json!({ "account": "member" }))).await;
    assert_eq!((status, error(&body)), (StatusCode::SERVICE_UNAVAILABLE, Some("passkeys_unavailable")), "{body}");
    rig.prove("boss", &boss, false).await;
    let (status, _, body) = rig.call("POST", "/api/v0/admin/accounts/member/invitation", Some(&boss), Some(json!({ "method": "password" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let url = body["url"].as_str().unwrap().to_owned();
    let token = url.split("invitation=").nth(1).and_then(|rest| rest.split('&').next()).unwrap().to_owned();
    let (status, _, body) = rig.call("POST", "/api/v0/invitation/password", None, Some(json!({ "account": "member", "invitation": token, "password": NEW_PASSWORD }))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _) = rig.whoami(&member).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the password set at the link ended the session");
    let member = rig.signed_in("member", NEW_PASSWORD).await;

    let (m, o, b) = (Some(member_id), Some(other_id), Some(boss_id));
    let row = |kind: &str, actor_kind: &str, actor: Option<i64>, subject: Option<i64>| (kind.to_owned(), actor_kind.to_owned(), actor, subject, ip.clone());
    let expected = vec![
        row("sign_in.refused", "visitor", None, m),
        row("sign_in.refused", "visitor", None, None),
        row("sign_in.ok", "account", b, b),
        row("sign_in.ok", "account", m, m),
        row("sign_in.ok", "account", o, o),
        row("invitation.issued", "account", b, m),
        row("account.disabled", "account", b, o),
        row("account.enabled", "account", b, o),
        row("sign_in.ok", "account", o, o),
        row("invitation.issued", "account", b, m),
        row("invitation.used", "account", m, m),
        row("account.password_changed", "account", m, m),
        row("sign_in.ok", "account", m, m),
    ];
    assert_eq!(audit_rows(&rig).await, expected);
    let reason: Value = sqlx::query_scalar("SELECT detail FROM audit_events WHERE kind = 'sign_in.refused' AND subject_account_id = $1").bind(member_id).fetch_one(&rig.db).await.unwrap();
    assert_eq!(reason, json!({ "method": "password", "reason": "bad_credentials" }));
    // No secret and no name typed for an account that does not exist reaches the table.
    for secret in [PASSWORD, NEW_PASSWORD, "a wrong password entirely", "ghost-typed-name", token.as_str(), boss.as_str(), member.as_str()] {
        let found: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE concat_ws(' ', kind, actor_name, subject_name, machine_id, machine_label, ip, detail::text) LIKE '%' || $1 || '%'")
            .bind(secret)
            .fetch_one(&rig.db)
            .await
            .unwrap();
        assert_eq!(found, 0, "a secret reached the audit trail");
    }

    // An administrator reads everything, newest first, by page and by filter; a member may not.
    let (status, _, body) = rig.call("GET", "/api/v0/admin/activity", Some(&member), None).await;
    assert_eq!((status, error(&body)), (StatusCode::FORBIDDEN, Some("admin_required")));
    let (status, headers, page) = rig.call("GET", "/api/v0/admin/activity", Some(&boss), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(page["events"].as_array().unwrap().len(), 13);
    assert_eq!(page["next"], Value::Null);
    let newest = &page["events"][0];
    assert_eq!((newest["kind"].as_str(), newest["actorName"].as_str(), newest["subjectName"].as_str(), newest["ip"].as_str()), (Some("sign_in.ok"), Some("member"), Some("member"), ip.as_deref()));
    let mut seen = Vec::new();
    let mut before: Option<i64> = None;
    for expected_len in [5, 5, 3] {
        let uri = match before {
            Some(id) => format!("/api/v0/admin/activity?limit=5&before={id}"),
            None => "/api/v0/admin/activity?limit=5".to_owned(),
        };
        let (status, _, page) = rig.call("GET", &uri, Some(&boss), None).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let ids: Vec<i64> = page["events"].as_array().unwrap().iter().map(|event| event["id"].as_i64().unwrap()).collect();
        assert_eq!(ids.len(), expected_len);
        seen.extend(ids);
        before = page["next"].as_i64();
    }
    assert_eq!(before, None, "the last page names no next one");
    let mut unique = seen.clone();
    unique.dedup();
    assert_eq!(unique.len(), 13, "each record on one page only");
    let (_, _, page) = rig.call("GET", "/api/v0/admin/activity?kind=invitations", Some(&boss), None).await;
    assert_eq!(kinds_of(&page), ["invitation.used", "invitation.issued", "invitation.issued"]);
    let (_, _, page) = rig.call("GET", &format!("/api/v0/admin/activity?account={other_id}"), Some(&boss), None).await;
    assert_eq!(kinds_of(&page), ["sign_in.ok", "account.enabled", "account.disabled", "sign_in.ok"]);
    for bad in ["limit=0", "limit=201", "before=x", "kind=everything", "account=-1"] {
        let (status, _, body) = rig.call("GET", &format!("/api/v0/admin/activity?{bad}"), Some(&boss), None).await;
        assert_eq!((status, error(&body)), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{bad}");
    }

    // A machine online, the member holding an access to it: the member sees its connection
    // records, without the machine's address; the other account sees none of it.
    let machine = "dsh-a1a1a1a1a1a1";
    machine_grants::grant(rig.accounts.pool(), machine, member_id, Some("test"), None).await.unwrap();
    rig.now.fetch_add(1000, Ordering::SeqCst);
    assert!(audit::record(rig.accounts.pool(), rig.now_ms(), Event::new(kind::MACHINE_ONLINE, Actor::Machine(machine.into())).ip(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7))), None).await);

    // A member reads its own records only, with an address where it acted or a visitor tried it.
    let (status, _, page) = rig.call("GET", "/api/v0/account/activity", Some(&member), None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let own: Vec<(String, Option<String>, Option<String>)> =
        page["events"].as_array().unwrap().iter().map(|event| (event["kind"].as_str().unwrap().to_owned(), event["actorName"].as_str().map(str::to_owned), event["ip"].as_str().map(str::to_owned))).collect();
    let mine = |kind: &str, actor: Option<&str>, shown: bool| (kind.to_owned(), actor.map(str::to_owned), if shown { ip.clone() } else { None });
    assert_eq!(
        own,
        [
            mine("machine.online", None, false),
            mine("sign_in.ok", Some("member"), true),
            mine("account.password_changed", Some("member"), true),
            mine("invitation.used", Some("member"), true),
            mine("invitation.issued", Some("boss"), false),
            mine("invitation.issued", Some("boss"), false),
            mine("sign_in.ok", Some("member"), true),
            mine("sign_in.refused", None, true),
        ]
    );
    let (_, _, page) = rig.call("GET", "/api/v0/account/activity", Some(&other), None).await;
    assert_eq!(kinds_of(&page), ["sign_in.ok", "account.enabled", "account.disabled", "sign_in.ok"]);
    assert_eq!(page["events"][1]["ip"], Value::Null, "the administrator's address is not the member's to see");
    // The administrators' filters are not a member's: they are ignored, not obeyed.
    let (_, _, page) = rig.call("GET", &format!("/api/v0/account/activity?account={member_id}&limit=2"), Some(&other), None).await;
    assert_eq!(kinds_of(&page), ["sign_in.ok", "account.enabled"]);
    assert!(page["next"].is_i64());

    // An access that ended is recorded once per end, at the end, by the Hub; a renewal moves the
    // end and the next end is recorded again.
    let pool = rig.accounts.pool();
    let end = rig.now_ms() as i64 + 1000;
    machine_grants::grant(pool, "dsh-b2b2b2b2b2b2", other_id, Some("test"), Some(end)).await.unwrap();
    assert_eq!(audit::record_expired_accesses(pool, rig.now_ms()).await.unwrap(), 0, "not yet");
    assert_eq!(audit::record_expired_accesses(pool, end as u64).await.unwrap(), 1);
    assert_eq!(audit::record_expired_accesses(pool, end as u64 + 60_000).await.unwrap(), 0, "once per end");
    let later = end + 5000;
    machine_grants::renew(pool, "dsh-b2b2b2b2b2b2", other_id, Some(later), Some("test")).await.unwrap().expect("a live access");
    assert_eq!(audit::record_expired_accesses(pool, later as u64).await.unwrap(), 1, "the renewed end");
    let ends: Vec<(String, Option<i64>, i64)> =
        sqlx::query_as("SELECT actor_kind, subject_account_id, floor(extract(epoch FROM at) * 1000)::bigint FROM audit_events WHERE kind = 'machine.access_expired' ORDER BY at").fetch_all(&rig.db).await.unwrap();
    assert_eq!(ends, [("hub".to_owned(), o, end), ("hub".to_owned(), o, later)]);

    // The retention: 0 keeps everything, a year deletes what is older.
    let year_ms = 365 * 24 * 60 * 60 * 1000;
    assert!(audit::record(pool, rig.now_ms() - year_ms - 1, Event::new(kind::SIGN_OUT, Actor::Account(member_id)).subject(member_id), None).await);
    assert_eq!(audit::prune(pool, 0, rig.now_ms()).await.unwrap(), 0);
    assert_eq!(audit::prune(pool, 365, rig.now_ms()).await.unwrap(), 1);
    assert_eq!(audit::prune(pool, 365, rig.now_ms()).await.unwrap(), 0);
    rig.cleanup().await;
}

/// A machine granted to another account while its only account is being deleted stays
/// (2026-12-05, a finding of the independent review: the deletion read "the machines only it
/// reaches", a grant to another account committed, and the deletion removed the machine with that
/// grant). A grant takes the machine's lock (`machine_grants::lock_machine`) and so does the
/// deletion, for every machine the account reaches, before it decides: here the grant holds the
/// lock, the deletion waits, and then it sees the machine shared and keeps it.
#[tokio::test]
async fn a_machine_granted_to_another_account_during_a_deletion_stays() {
    let Some(rig) = rig("delete_race").await else { return };
    rig.account("boss", Some(PASSWORD)).await;
    rig.account("member", Some(PASSWORD)).await;
    let (member_id, boss_id) = (rig.id("member").await, rig.id("boss").await);
    allowlist::allow(&rig.db, "race-laptop", &[9; 32], "Race laptop", Some("member")).await.expect("the member's machine");
    machine_grants::grant(&rig.db, "race-laptop", member_id, Some("test"), None).await.expect("the member's access");
    assert_eq!(rig.accounts.machines_only_of(member_id).await.unwrap().len(), 1, "only the member reaches it");
    // The administrator's grant, written and holding the machine's lock, not committed yet.
    let mut grant = rig.db.begin().await.unwrap();
    let granter: i32 = sqlx::query_scalar("SELECT pg_backend_pid()").fetch_one(&mut *grant).await.unwrap();
    machine_grants::grant_in(&mut grant, "race-laptop", boss_id, Some("test"), None).await.expect("the administrator's access");
    let accounts = rig.accounts.clone();
    let deletion = tokio::spawn(async move { accounts.delete("member").await });
    let waiting = async {
        while sqlx::query_scalar::<_, i64>("SELECT count(*) FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid))").bind(granter).fetch_one(&rig.db).await.unwrap() == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), waiting).await.expect("the deletion waits for the machine's lock");
    grant.commit().await.unwrap();
    let deleted = deletion.await.expect("the deletion task").expect("the deletion");
    assert!(deleted.machines.is_empty(), "the machine is shared now: {:?}", deleted.machines);
    let row: Option<String> = sqlx::query_scalar("SELECT label FROM device_allowlist WHERE device_id = 'race-laptop' AND revoked_at IS NULL").fetch_optional(&rig.db).await.unwrap();
    assert_eq!(row.as_deref(), Some("Race laptop"), "the allowlist row stays");
    let grants: Vec<i64> = sqlx::query_scalar("SELECT account_id FROM machine_grants WHERE machine_id = 'race-laptop' AND revoked_at IS NULL").fetch_all(&rig.db).await.unwrap();
    assert_eq!(grants, [boss_id], "the administrator's access stays, the member's went with it");
    rig.cleanup().await;
}
