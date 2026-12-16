//! Passkeys on the web (design hub-admission-2026-12-02) against real PostgreSQL,
//! run only when ${BT}DRC_PG_URL${BT} is set: the passkey routes of the router with the crate's
//! soft authenticator (`webauthn-authenticator-rs` `SoftPasskey`: a non-resident ES256 software
//! passkey that asserts from an allow list, so the rig relaxes the Hub's resident-key and
//! discoverable policy; the live check covers those). Every account is deleted at the end.
//!
//! Covered: registration through a valid invitation; the sign-in (the web cookie, whoami 200);
//! a replayed signature counter refused; a wrong origin refused; the invitation single-use and
//! expiring; a second registration under the same name refused (409); client web with a password
//! refused; an invitation does what it was issued for and nothing else (2026-12-06): a password
//! one sets the account's password at the link and registers no passkey, a passkey one sets no
//! password, and the page that opens a link is told which it is. An account with several passkeys
//! (one per device) removes one itself after a single-use proof (2026-12-06); the last way to sign
//! in stays.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::{to_bytes, Body};
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use dsh_remote_hub::{
    accounts::{Accounts, PasswordPolicy},
    conn::ConnConfig,
    dotenv,
    hub::{Admission, Clock, Hub},
    passkeys,
    router::{router, AppState, PublicOrigin, CSRF_HEADER, CSRF_VALUE},
    sessions,
    store::Store,
    totp,
    webauthn::PasskeyPolicy,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::postgres::PgPool;
use tower::ServiceExt;
use webauthn_authenticator_rs::{softpasskey::SoftPasskey, AuthenticatorBackendHashedClientData};
use webauthn_rs_core::proto::{CreationChallengeResponse, PublicKeyCredentialCreationOptions, PublicKeyCredentialRequestOptions, RegisterPublicKeyCredential, RequestChallengeResponse};

/// The key the test stores seal authenticator secrets under: one key for every store of a
/// test, as a Hub and its command line share one key file.
fn test_key() -> dsh_remote_hub::sealed::Sealer {
    dsh_remote_hub::sealed::Sealer::new(&[7; dsh_remote_hub::sealed::KEY_BYTES])
}

const PASSWORD: &str = "correct horse battery staple";
const PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 21)), 40000);
// The Hub's public origin: the passkey relying party takes its host, and a browser (and the
// crate) refuse an IP literal, so the rig is named as the web client names it.
const ORIGIN: &str = "http://localhost:50590";


struct Rig {
    app: Router,
    accounts: Arc<Accounts>,
    admin: PgPool,
    now: Arc<AtomicU64>,
    name: String,
    soft: std::sync::Mutex<SoftPasskey>,
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The client data JSON a browser would sign for `challenge`, from `origin`.
fn client_data(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({ "type": kind, "challenge": b64(challenge), "origin": origin, "crossOrigin": false })).unwrap()
}

async fn rig(tag: &str, days: u64) -> Option<Rig> {
    let Some(pg) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("skipped: DRC_PG_URL is not set (in-memory Hub)");
        return None;
    };
    let store = Store::connect(&pg).await.expect("connect + migrate");
    let pool = store.pool().expect("a connected store has a pool").clone();
    let admin = sqlx::postgres::PgPoolOptions::new().max_connections(2).connect(&pg).await.unwrap();
    let now = Arc::new(AtomicU64::new(1_700_000_000_000 + days * 86_400_000));
    let clock: Clock = {
        let now = now.clone();
        Arc::new(move || now.load(Ordering::SeqCst))
    };
    let hub = Arc::new(Hub::with_clock_and_store(clock.clone(), store));
    hub.set_admission(Admission::Closed);
    let rp = dsh_remote_hub::webauthn::RelyingParty::new(ORIGIN, PasskeyPolicy::SOFT_AUTHENTICATOR_TESTS, clock.clone()).expect("the relying party");
    let accounts = Arc::new(Accounts::new(pool, PasswordPolicy::TEST, clock).with_passkeys(Some(rp)).with_secrets(test_key()));
    let name = format!("{tag}-{}-{}", std::process::id(), nanos() % 1_000_000_000);
    let state = AppState { hub: hub.clone(), conn: ConnConfig::default(), origin: PublicOrigin::parse(ORIGIN).unwrap(), accounts: Some(accounts.clone()), tunnel: dsh_remote_hub::tunnel::TunnelState::default() };
    let app = router(state);
    Some(Rig { app, accounts, admin, now, name, soft: std::sync::Mutex::new(SoftPasskey::new(true)) })
}

impl Rig {
    fn advance_ms(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }

    async fn call(&self, method: &str, uri: &str, headers: &[(&str, String)], body: Option<Value>) -> (StatusCode, HeaderMap, Value) {
        let mut builder = Request::builder().method(method).uri(uri).header("host", "localhost:50590");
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
        let text = String::from_utf8_lossy(&bytes).to_string();
        (status, headers, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    fn csrf(&self) -> Vec<(&'static str, String)> {
        vec![(CSRF_HEADER, CSRF_VALUE.to_owned())]
    }

    fn cookie_header(&self, value: &str) -> Vec<(&'static str, String)> {
        vec![(header::COOKIE.as_str(), format!("{}={value}", sessions::COOKIE_NAME))]
    }

    /// Creation options for a passkey, as the browser receives them, then the credential the soft
    /// authenticator makes for them (client data of the rig's origin unless told otherwise).
    fn create(&self, options: &Value, origin: &str) -> RegisterPublicKeyCredential {
        let options: CreationChallengeResponse = serde_json::from_value(options.clone()).expect("creation options");
        let PublicKeyCredentialCreationOptions { ref challenge, .. } = options.public_key;
        let client_data = client_data("webauthn.create", &challenge, origin);
        let mut credential = self.soft.lock().unwrap().perform_register(Sha256::digest(&client_data).to_vec(), options.public_key, 1_000).expect("the soft authenticator registers");
        credential.response.client_data_json = client_data;
        credential
    }

    /// An assertion for sign-in options, as the browser receives them.
    fn assert_credential(&self, options: &Value, origin: &str) -> webauthn_rs_core::proto::PublicKeyCredential {
        let options: RequestChallengeResponse = serde_json::from_value(options.clone()).expect("sign-in options");
        let PublicKeyCredentialRequestOptions { ref challenge, .. } = options.public_key;
        let client_data = client_data("webauthn.get", &challenge, origin);
        let mut credential = self.soft.lock().unwrap().perform_auth(Sha256::digest(&client_data).to_vec(), options.public_key, 1_000).expect("the soft authenticator asserts");
        credential.response.client_data_json = client_data;
        credential
    }

    async fn register_options(&self, invitation: &str) -> Value {
        let (status, _, body) = self.call("POST", "/api/v0/webauthn/register/options", &self.csrf(), Some(json!({ "account": self.name, "invitation": invitation }))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn register(&self, invitation: &str, passkey_name: &str, credential: &RegisterPublicKeyCredential) -> (StatusCode, Value) {
        let body = json!({ "account": self.name, "invitation": invitation, "name": passkey_name, "credential": serde_json::to_value(credential).unwrap() });
        let (status, _, body) = self.call("POST", "/api/v0/webauthn/register", &self.csrf(), Some(body)).await;
        (status, body)
    }

    async fn sign_in_options(&self) -> Value {
        let (status, headers, body) = self.call("GET", "/api/v0/webauthn/options", &[], None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
        body
    }

    async fn verify(&self, credential: &webauthn_rs_core::proto::PublicKeyCredential, keep: bool) -> (StatusCode, HeaderMap, Value) {
        let (status, headers, body) = self.call("POST", "/api/v0/webauthn/verify", &self.csrf(), Some(json!({ "credential": serde_json::to_value(credential).unwrap(), "keepSignedIn": keep }))).await;
        (status, headers, body)
    }

    /// Two-step sign-in on for the account (the owner's rule of 2026-12-03 locks the passkey
    /// list and the invitation route behind it): a pending secret verified with the code of the
    /// rig's clock.
    async fn totp_on(&self) {
        let account_id: i64 = sqlx::query_scalar("SELECT id FROM accounts WHERE name = $1").bind(&self.name).fetch_one(&self.admin).await.unwrap();
        let setup = self.accounts.totp_setup(account_id).await.expect("a pending secret");
        self.accounts.totp_verify(account_id, &totp::code(&setup.secret, self.now.load(Ordering::SeqCst)).expect("the secret is base32")).await.expect("two-step sign-in on");
    }

    /// A single-use proof of the account's passkey for the session `cookie`: the prove options,
    /// the soft authenticator's assertion, then `POST /api/v0/prove`. Asserts the 200.
    async fn prove_with_passkey(&self, cookie: &str) {
        let (status, _, options) = self.call("GET", "/api/v0/prove/options", &self.cookie_header(cookie), None).await;
        assert_eq!(status, StatusCode::OK, "{options}");
        let assertion = serde_json::to_value(self.assert_credential(&options, ORIGIN)).unwrap();
        let mut headers = self.csrf();
        headers.extend(self.cookie_header(cookie));
        let (status, _, body) = self.call("POST", "/api/v0/prove", &headers, Some(json!({ "assertion": assertion }))).await;
        assert_eq!(status, StatusCode::OK, "the proof: {body}");
    }

    async fn passkey_rows(&self) -> Vec<(String, i64, String)> {
        sqlx::query_as("SELECT name, sign_count, algorithm FROM passkeys WHERE account_id = (SELECT id FROM accounts WHERE name = $1) ORDER BY id")
            .bind(&self.name)
            .fetch_all(&self.admin)
            .await
            .unwrap()
    }

    async fn cleanup(&self) {
        for table in ["account_invitations", "passkeys", "account_sessions"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE account_id = (SELECT id FROM accounts WHERE name = $1)")).bind(&self.name).execute(&self.admin).await.unwrap_or_else(|e| panic!("cleanup of {table}: {e}"));
        }
        sqlx::query("DELETE FROM audit_events WHERE subject_account_id = (SELECT id FROM accounts WHERE name = $1) OR actor_account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&self.name).execute(&self.admin).await.unwrap();
        sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&self.name).execute(&self.admin).await.unwrap();
    }
}

fn cookie_value(headers: &HeaderMap) -> String {
    let set = headers.get(header::SET_COOKIE).expect("a Set-Cookie header").to_str().unwrap();
    set.split(';').next().and_then(|pair| pair.split_once('=')).map(|(_, v)| v.to_owned()).expect("the cookie value")
}

async fn occurrences(pool: &PgPool, needle: &str) -> Vec<String> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT table_name || '.' || column_name FROM information_schema.columns WHERE table_schema = 'public' AND data_type IN ('text', 'character varying') \
         AND table_name IN ('accounts', 'account_sessions', 'account_invitations', 'passkeys')",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut found = Vec::new();
    for (column,) in rows {
        let (table, name) = column.split_once('.').unwrap();
        let n: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table} WHERE {name} = $1")).bind(needle).fetch_one(pool).await.unwrap();
        if n > 0 {
            found.push(column);
        }
    }
    found
}

/// An invitation does what it was issued for and nothing else (2026-12-06): the page that opens
/// a link is told what it does; a passkey invitation registers and sets no password; a password
/// invitation sets the password, once, and registers nothing; each refusal leaves the invitation
/// live for its purpose; its look-up tells nothing about names, it lives 15 minutes like a passkey
/// one, and of two uses at once exactly one goes through. The audit trail names the method of each
/// use.
#[tokio::test]
async fn an_invitation_is_for_a_passkey_or_for_a_password() {
    /// What the Hub says a link does: `POST /api/v0/invitation`, the token in a body (never in a
    /// query string, which a proxy's access log keeps).
    async fn ask(rig: &Rig, token: &str) -> (StatusCode, HeaderMap, Value) {
        rig.call("POST", "/api/v0/invitation", &rig.csrf(), Some(json!({ "account": rig.name, "invitation": token }))).await
    }
    let Some(rig) = rig("method", 3).await else { return };
    let created = rig.accounts.add(&rig.name).await.expect("add the account");
    assert_eq!(created.invitation.method, passkeys::InvitationMethod::Passkey, "an invitation nothing was asked for is a passkey one");
    let set = |token: &str, password: &str| json!({ "account": rig.name, "invitation": token, "password": password });
    let passkey_token = &created.invitation.token;

    // The passkey invitation of the creation: said to the page; it sets no password, and that
    // refusal leaves it live for its passkey.
    let (status, headers, body) = ask(&rig, passkey_token).await;
    assert_eq!((status, body["method"].as_str(), body["expiresAt"].as_u64()), (StatusCode::OK, Some("passkey"), Some(created.invitation.expires_at_ms)), "{body}");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let (status, _, body) = rig.call("POST", "/api/v0/invitation/password", &rig.csrf(), Some(set(passkey_token, PASSWORD))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{body}");
    let options = rig.register_options(passkey_token).await;
    let credential = rig.create(&options, ORIGIN);
    assert_eq!(rig.register(passkey_token, "Soft passkey", &credential).await.0, StatusCode::NO_CONTENT);

    // A password invitation: no creation options; a password under the policy's minimum is
    // refused and spends nothing; the password is set with it, once, and signs in.
    let password_token = rig.accounts.invite_with(&rig.name, "test", passkeys::InvitationMethod::Password).await.expect("a password invitation").invitation.token;
    let (status, _, body) = ask(&rig, &password_token).await;
    assert_eq!((status, body["method"].as_str()), (StatusCode::OK, Some("password")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/webauthn/register/options", &rig.csrf(), Some(json!({ "account": rig.name, "invitation": password_token }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/invitation/password", &rig.csrf(), Some(set(&password_token, "too short"))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{body}");
    let (status, headers, body) = rig.call("POST", "/api/v0/invitation/password", &rig.csrf(), Some(set(&password_token, PASSWORD))).await;
    assert_eq!((&status, &body), (&StatusCode::NO_CONTENT, &Value::Null), "{body}");
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    let (status, _, body) = rig.call("POST", "/api/v0/invitation/password", &rig.csrf(), Some(set(&password_token, PASSWORD))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "the invitation answers once: {body}");
    let (_, _, body) = ask(&rig, &password_token).await;
    assert_eq!(body["error"].as_str(), Some("invitation_invalid"), "spent: {body}");
    let (status, _, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": rig.name, "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::OK, "the password set at the link signs in: {body}");
    let stored: Option<String> = sqlx::query_scalar("SELECT password_hash FROM accounts WHERE name = $1").bind(&rig.name).fetch_one(&rig.admin).await.unwrap();
    assert!(stored.is_some_and(|hash| hash.starts_with("$argon2id$")), "an Argon2id string, never the password");

    // The look-up tells nothing about names: an unknown account answers like a dead link, on
    // both routes.
    let (status, _, body) = rig.call("POST", "/api/v0/invitation", &rig.csrf(), Some(json!({ "account": "nobody-here", "invitation": password_token }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/invitation/password", &rig.csrf(), Some(json!({ "account": "nobody-here", "invitation": password_token, "password": PASSWORD }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{body}");

    // A password link lives 15 minutes, like a passkey one; afterwards it opens nothing.
    let late = rig.accounts.invite_with(&rig.name, "test", passkeys::InvitationMethod::Password).await.expect("a password invitation").invitation.token;
    rig.advance_ms(passkeys::INVITATION_LIFETIME_MS + 1);
    let (status, _, body) = ask(&rig, &late).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/invitation/password", &rig.csrf(), Some(set(&late, PASSWORD))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{body}");

    // Two uses of one link at once: exactly one sets the password (the consume is one UPDATE
    // that sees the first use, so the other transaction rolls its password back).
    let once = rig.accounts.invite_with(&rig.name, "test", passkeys::InvitationMethod::Password).await.expect("a password invitation").invitation.token;
    let (first, second) = tokio::join!(rig.accounts.password_through_invitation(&rig.name, &once, PASSWORD), rig.accounts.password_through_invitation(&rig.name, &once, PASSWORD));
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1, "exactly one of the two uses went through: {} {}", first.is_err(), second.is_err());

    // A spent invitation is in no table as text, and the audit trail names each use.
    assert!(occurrences(&rig.admin, &password_token).await.is_empty(), "the token is in no table");
    let recorded: Vec<(String, Value)> = sqlx::query_as("SELECT kind, detail FROM audit_events WHERE subject_account_id = (SELECT id FROM accounts WHERE name = $1) AND kind IN ('invitation.used', 'account.password_changed') ORDER BY at, id")
        .bind(&rig.name)
        .fetch_all(&rig.admin)
        .await
        .unwrap();
    let expected: Vec<(String, Value)> = vec![
        ("invitation.used".into(), json!({ "method": "passkey", "passkey": "Soft passkey" })),
        ("invitation.used".into(), json!({ "method": "password" })),
        ("account.password_changed".into(), json!({ "by": "invitation" })),
    ];
    // (The records are the routes' to write: the two uses at once went through the store alone.)
    assert_eq!(recorded, expected);
    rig.cleanup().await;
}

/// Where the Hub has passkeys the administrator still chooses (2026-12-06): the default link is a
/// passkey one, a password link is issued when asked for, the page is told which a link is, and a
/// password link does what it says beside working passkeys.
#[tokio::test]
async fn an_administrator_chooses_a_password_link_where_the_hub_has_passkeys() {
    let Some(rig) = rig("choice", 3).await else { return };
    let guest = format!("{}-guest", rig.name);
    let friend = format!("{}-friend", rig.name);
    let created = rig.accounts.add(&rig.name).await.expect("the account");
    // The first account of a Hub is its administrator; this rig shares the dev database's public
    // schema, so the flag is set directly.
    sqlx::query("UPDATE accounts SET is_admin = true WHERE name = $1").bind(&rig.name).execute(&rig.admin).await.unwrap();
    let options = rig.register_options(&created.invitation.token).await;
    let credential = rig.create(&options, ORIGIN);
    assert_eq!(rig.register(&created.invitation.token, "Soft passkey", &credential).await.0, StatusCode::NO_CONTENT);
    let options = rig.sign_in_options().await;
    let (status, headers, body) = rig.verify(&rig.assert_credential(&options, ORIGIN), false).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let cookie = cookie_value(&headers);
    let mut signed = rig.csrf();
    signed.extend(rig.cookie_header(&cookie));
    let token = |invitation: &Value| invitation["url"].as_str().expect("the link").split("invitation=").nth(1).and_then(|rest| rest.split('&').next()).unwrap().to_owned();

    // Nothing asked for: a passkey link, the one this Hub can use. Asked for: a password link.
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("POST", "/api/v0/admin/accounts", &signed, Some(json!({ "account": guest }))).await;
    assert_eq!((status, body["invitation"]["method"].as_str()), (StatusCode::OK, Some("passkey")), "{body}");
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("POST", "/api/v0/admin/accounts", &signed, Some(json!({ "account": friend, "invitation": "password" }))).await;
    assert_eq!((status, body["invitation"]["method"].as_str(), body["account"]["hasPassword"].as_bool()), (StatusCode::OK, Some("password"), Some(false)), "{body}");
    let link = token(&body["invitation"]);

    // The page is told what the link does, and it does that: the password is set at the link and
    // signs in, while the account has no passkey.
    let (status, _, body) = rig.call("POST", "/api/v0/invitation", &rig.csrf(), Some(json!({ "account": friend, "invitation": link }))).await;
    assert_eq!((status, body["method"].as_str()), (StatusCode::OK, Some("password")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/invitation/password", &rig.csrf(), Some(json!({ "account": friend, "invitation": link, "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": friend, "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The rig's cleanup knows its own account only.
    for other in [&guest, &friend] {
        for table in ["audit_events", "account_sessions", "account_invitations"] {
            let sql = if table == "audit_events" { "DELETE FROM audit_events WHERE subject_account_id = (SELECT id FROM accounts WHERE name = $1)" } else { &format!("DELETE FROM {table} WHERE account_id = (SELECT id FROM accounts WHERE name = $1)") };
            sqlx::query(sql).bind(other).execute(&rig.admin).await.unwrap_or_else(|e| panic!("cleanup of {table}: {e}"));
        }
        sqlx::query("DELETE FROM accounts WHERE name = $1").bind(other).execute(&rig.admin).await.unwrap();
    }
    rig.cleanup().await;
}

#[tokio::test]
async fn register_through_an_invitation_sign_in_with_the_cookie_and_whoami() {
    let Some(rig) = rig("saprobe-reg", 2000).await else { return };
    // account add asks for no password and issues the invitation (the URL is the binary's).
    let created = rig.accounts.add(&rig.name).await.expect("add the account");
    assert!(!created.account.has_password, "a new account has no password");
    assert!(sessions::looks_like_cookie_value(&created.invitation.token));
    assert_eq!(created.invitation.expires_at_ms, rig.now.load(Ordering::SeqCst) + passkeys::INVITATION_LIFETIME_MS);
    let hash = sessions::token_hash(&created.invitation.token);
    let stored: Option<Vec<u8>> = sqlx::query_scalar("SELECT token_hash FROM account_invitations WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&rig.name).fetch_one(&rig.admin).await.unwrap();
    assert_eq!(stored.as_deref(), Some(hash.as_slice()), "the table keeps the SHA-256 of the token only");
    assert!(occurrences(&rig.admin, &created.invitation.token).await.is_empty(), "the invitation token is in no table");

    // Creation options: the invitation must be live; the credential the browser makes is stored.
    let options = rig.register_options(&created.invitation.token).await;
    assert_eq!(options["publicKey"]["user"]["name"], rig.name);
    assert_eq!(options["publicKey"]["rp"]["id"], "localhost");
    // A second page took its options while the invitation was still live.
    let stale = rig.register_options(&created.invitation.token).await;
    let credential = rig.create(&options, ORIGIN);
    let (status, body) = rig.register(&created.invitation.token, "Soft passkey", &credential).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(rig.passkey_rows().await, vec![("Soft passkey".to_owned(), 0, "ES256".to_owned())]);

    // Single use: the invitation registers nothing again, not even with options taken earlier.
    let again = rig.create(&stale, ORIGIN);
    let (status, body) = rig.register(&created.invitation.token, "Second", &again).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/webauthn/register/options", &rig.csrf(), Some(json!({ "account": rig.name, "invitation": created.invitation.token }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")));
    assert_eq!(rig.passkey_rows().await.len(), 1);

    // Sign in: the challenge is free of the cookie; the assertion buys the web cookie.
    let options = rig.sign_in_options().await;
    assert!(options["publicKey"]["allowCredentials"].as_array().is_some_and(|a| !a.is_empty()), "the allow-list flow offers the account's passkeys: {options}");
    let assertion = rig.assert_credential(&options, ORIGIN);
    let (status, headers, body) = rig.verify(&assertion, false).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let set = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set.contains("Path=/; HttpOnly; SameSite=Strict; Max-Age=43200") && !set.contains("Secure") && !set.contains("Domain="), "{set}");
    let cookie = cookie_value(&headers);
    assert!(occurrences(&rig.admin, &cookie).await.is_empty(), "the cookie value is in no table");
    let (status, _, body) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["account"].as_str()), (StatusCode::OK, Some(rig.name.as_str())), "{body}");
    assert_eq!(rig.passkey_rows().await[0].1, 1, "the signature counter of the assertion is recorded");
    // The owner's rule of 2026-12-03 (20:35): a registered passkey is a second factor, so the
    // passkey-only session is unlocked at once - whoami counts the passkey and says so, and the
    // same cookie reads the list.
    let (status, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, whoami["totpEnabled"].as_bool(), whoami["passkeys"].as_i64(), whoami["secondFactorOn"].as_bool()), (StatusCode::OK, Some(false), Some(1), Some(true)), "{whoami}");
    let (status, _, body) = rig.call("GET", "/api/v0/passkeys", &rig.cookie_header(&cookie), None).await;
    assert_eq!((status, body["passkeys"][0]["name"].as_str()), (StatusCode::OK, Some("Soft passkey")), "{body}");
    // The audit trail: the invitation used, with the passkey's name, and the passkey sign-in.
    // The invitation refused the second time wrote nothing.
    let recorded: Vec<(String, String, Value)> = sqlx::query_as("SELECT kind, actor_kind, detail FROM audit_events WHERE subject_account_id = (SELECT id FROM accounts WHERE name = $1) ORDER BY at, id")
        .bind(&rig.name)
        .fetch_all(&rig.admin)
        .await
        .unwrap();
    let expected: Vec<(String, String, Value)> = vec![
        ("invitation.used".into(), "account".into(), json!({ "method": "passkey", "passkey": "Soft passkey" })),
        ("sign_in.ok".into(), "account".into(), json!({ "method": "passkey", "keepSignedIn": false })),
    ];
    assert_eq!(recorded, expected);
    rig.cleanup().await;
}

#[tokio::test]
async fn a_replayed_assertion_a_wrong_origin_and_an_unknown_challenge_are_refused() {
    let Some(rig) = rig("saprobe-replay", 2100).await else { return };
    let created = rig.accounts.add(&rig.name).await.unwrap();
    let options = rig.register_options(&created.invitation.token).await;
    let credential = rig.create(&options, ORIGIN);
    assert_eq!(rig.register(&created.invitation.token, "Soft passkey", &credential).await.0, StatusCode::NO_CONTENT);

    // A wrong origin in the client data: the crate refuses it (401, passkey_refused), the
    // counter does not move.
    let options = rig.sign_in_options().await;
    let foreign = rig.assert_credential(&options, "http://evil.example:50590");
    let (status, headers, body) = rig.verify(&foreign, false).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("passkey_refused")), "{body}");
    assert!(headers.get(header::SET_COOKIE).is_none(), "a refused sign-in sets no cookie");

    // The signature counter must grow: assertion A (counter n) is held back, assertion B
    // (counter n+1) signs in, then A is replayed on its still-pending challenge and is refused.
    let first = rig.sign_in_options().await;
    let held = rig.assert_credential(&first, ORIGIN);
    let second = rig.sign_in_options().await;
    let newer = rig.assert_credential(&second, ORIGIN);
    assert_eq!(rig.verify(&newer, false).await.0, StatusCode::NO_CONTENT);
    let (status, _, body) = rig.verify(&held, false).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("passkey_refused")), "a replayed assertion shows a counter that did not grow: {body}");
    let counts: Vec<i64> = sqlx::query_scalar("SELECT sign_count FROM passkeys WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&rig.name).fetch_all(&rig.admin).await.unwrap();
    assert_eq!(counts, vec![3], "the counter of the replayed assertion did not overwrite the newer one");

    // The same assertion again on a fresh challenge: the client data names a challenge that was
    // never issued or already used.
    let (status, _, body) = rig.verify(&held, false).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("challenge_unknown")), "{body}");
    // Each refusal of a known passkey is recorded against its account, by a visitor.
    let refusals: Vec<(String, Value)> = sqlx::query_as("SELECT actor_kind, detail->'reason' FROM audit_events WHERE kind = 'sign_in.refused' AND subject_account_id = (SELECT id FROM accounts WHERE name = $1) ORDER BY at, id")
        .bind(&rig.name)
        .fetch_all(&rig.admin)
        .await
        .unwrap();
    let visitor = |reason: &str| ("visitor".to_owned(), json!(reason));
    assert_eq!(refusals, [visitor("passkey_refused"), visitor("passkey_refused"), visitor("challenge_unknown")]);

    // A credential the Hub does not know is refused before its challenge is read.
    let unknown = webauthn_rs_core::proto::PublicKeyCredential {
        id: "unknown".into(),
        raw_id: vec![9; 32],
        response: webauthn_rs_core::proto::AuthenticatorAssertionResponseRaw { authenticator_data: Vec::new(), client_data_json: Vec::new(), signature: Vec::new(), user_handle: None },
        extensions: Default::default(),
        type_: "public-key".into(),
    };
    let (status, _, body) = rig.verify(&unknown, false).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("passkey_refused")), "{body}");
    // ... and without a relying party attached, the routes answer 503.
    let bare = Accounts::new(rig.accounts.pool().clone(), PasswordPolicy::TEST, Arc::new(|| 0)).with_secrets(test_key());
    assert_eq!(bare.sign_in_options().await.unwrap_err().status(), 503);
    rig.cleanup().await;
}

#[tokio::test]
async fn invitations_are_single_use_and_expire_and_names_are_unique_per_account() {
    let Some(rig) = rig("saprobe-invite", 2200).await else { return };
    let created = rig.accounts.add(&rig.name).await.unwrap();
    // Another account's invitation does not open this account's registration.
    let other = format!("{}-other", rig.name);
    let created_other = rig.accounts.add(&other).await.unwrap();
    let (status, _, body) = rig.call("POST", "/api/v0/webauthn/register/options", &rig.csrf(), Some(json!({ "account": rig.name, "invitation": created_other.invitation.token }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")));
    // Expiry: 15 minutes later the invitation is dead (the clock is the rig's).
    rig.advance_ms(passkeys::INVITATION_LIFETIME_MS + 1);
    let (status, _, body) = rig.call("POST", "/api/v0/webauthn/register/options", &rig.csrf(), Some(json!({ "account": rig.name, "invitation": created.invitation.token }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("invitation_invalid")));
    // A new invitation (account invite) works; a second passkey under the same name is 409.
    let fresh = rig.accounts.invite(&rig.name, "hub-command").await.unwrap();
    assert_ne!(fresh.invitation.token, created.invitation.token);
    let options = rig.register_options(&fresh.invitation.token).await;
    let credential = rig.create(&options, ORIGIN);
    assert_eq!(rig.register(&fresh.invitation.token, "Laptop", &credential).await.0, StatusCode::NO_CONTENT);
    let fresh = rig.accounts.invite(&rig.name, "hub-command").await.unwrap();
    let options = rig.register_options(&fresh.invitation.token).await;
    let credential = rig.create(&options, ORIGIN);
    let (status, body) = rig.register(&fresh.invitation.token, "laptop", &credential).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("passkey_exists")), "a known name is refused (case-blind): {body}");
    assert!(rig.register_options(&fresh.invitation.token).await["publicKey"]["excludeCredentials"].as_array().is_some_and(|e| e.len() == 1), "a refused name does not consume the invitation and the registered credential is excluded");
    let (status, _, _) = rig.call("POST", "/api/v0/webauthn/register/options", &rig.csrf(), Some(json!({ "account": rig.name, "invitation": fresh.invitation.token, "name": "" }))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = rig.register(&fresh.invitation.token, "bad\nname", &credential).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")));
    // The signed-in account issues its own invitation through the route; another account's name
    // is refused; the URL carries the public origin and /register.
    let options = rig.sign_in_options().await;
    let assertion = rig.assert_credential(&options, ORIGIN);
    let (status, headers, _) = rig.verify(&assertion, true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(headers.get(header::SET_COOKIE).unwrap().to_str().unwrap().contains("Max-Age=2592000"), "keepSignedIn: 30 days");
    let cookie = cookie_value(&headers);
    let mut signed_in = rig.csrf();
    signed_in.push((header::COOKIE.as_str(), format!("{}={cookie}", sessions::COOKIE_NAME)));
    // The passkeys are the account's only factor: adding an authenticator asks for a proof of one
    // first (R1 of the 2026-12-04 flow review), then answers the pending secret.
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &signed_in, None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required")), "{body}");
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("POST", "/api/v0/totp/setup", &signed_in, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    rig.totp_on().await;
    let (status, _, body) = rig.call("POST", "/api/v0/invitations", &signed_in, Some(json!({ "account": other }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("not_your_account")));
    // An invitation asks for a proof too; another account's name was refused before it.
    let (status, _, body) = rig.call("POST", "/api/v0/invitations", &signed_in, Some(json!({ "account": rig.name }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required")), "{body}");
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("POST", "/api/v0/invitations", &signed_in, Some(json!({ "account": rig.name }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["url"].as_str().unwrap().starts_with(&format!("{ORIGIN}/register#invitation=")), "{}", body["url"]);
    assert!(occurrences(&rig.admin, body["url"].as_str().unwrap().split("#invitation=").nth(1).unwrap().split('&').next().unwrap()).await.is_empty(), "the route's token is stored hashed only");
    let (status, _, _) = rig.call("POST", "/api/v0/invitations", &rig.csrf(), Some(json!({ "account": rig.name }))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "no cookie, no invitation");
    sqlx::query("DELETE FROM account_invitations WHERE account_id = (SELECT id FROM accounts WHERE name = $1)").bind(&other).execute(&rig.admin).await.unwrap();
    sqlx::query("DELETE FROM accounts WHERE name = $1").bind(&other).execute(&rig.admin).await.unwrap();
    rig.cleanup().await;
}

/// The proof of a signed-in session with a passkey (the owner's rule of 2026-12-03 20:35):
/// `GET /api/v0/prove/options` answers a challenge that offers the account's passkeys, bound
/// to this session for five minutes and one use; `POST /api/v0/prove` with the assertion
/// records the proof like a code does (single-use by default, a trusted device on request) and moves
/// the signature counter like a sign-in's. The same assertion again is 401 `challenge_unknown`,
/// and another session's challenge is not this one's. Without a passkey the options are 409
/// `no_passkey`; with no second factor at all the prove routes stay locked.
#[tokio::test]
async fn a_passkey_proves_the_signed_in_session_once_per_challenge() {
    let Some(rig) = rig("passkey-prove", 2400).await else { return };
    // Signed in with the passkey: it is the session's second factor (two-step sign-in is off),
    // so the prove routes are open to this session.
    let created = rig.accounts.add(&rig.name).await.expect("add the account");
    let options = rig.register_options(&created.invitation.token).await;
    let credential = rig.create(&options, ORIGIN);
    let (status, body) = rig.register(&created.invitation.token, "Soft passkey", &credential).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let sign_in = rig.sign_in_options().await;
    let (status, headers, body) = rig.verify(&rig.assert_credential(&sign_in, ORIGIN), false).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let cookie = cookie_value(&headers);
    // The passkey sign-in is the session's proof of one Open (owner decision of 2026-12-15),
    // from its address only; it is no remembered proof.
    let (_, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((whoami["signInProofUntil"].as_u64(), whoami["rememberedProofUntil"].clone()), (Some(rig.now.load(Ordering::SeqCst) + 60_000), Value::Null), "{whoami}");
    let signed = |cookie: &str| -> Vec<(&'static str, String)> {
        let mut headers = rig.csrf();
        headers.extend(rig.cookie_header(cookie));
        headers
    };
    // The options: no-store, the account's one passkey offered, a challenge the soft
    // authenticator answers. A GET: the web client marks its POSTs only, so none is sent; a
    // foreign Origin is refused alike.
    let (status, response_headers, options) = rig.call("GET", "/api/v0/prove/options", &rig.cookie_header(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(response_headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(options["publicKey"]["allowCredentials"].as_array().map(Vec::len), Some(1), "{options}");
    let foreign = vec![(header::COOKIE.as_str(), format!("{}={cookie}", sessions::COOKIE_NAME)), (header::ORIGIN.as_str(), "https://evil.example".to_owned())];
    let (status, _, body) = rig.call("GET", "/api/v0/prove/options", &foreign, None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("origin_not_allowed")), "{body}");
    // The assertion proves: 200 with the factor, single-use by default; the signature counter
    // moved; whoami reports nothing of a single-use proof.
    let assertion = serde_json::to_value(rig.assert_credential(&options, ORIGIN)).unwrap();
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &signed(&cookie), Some(json!({ "assertion": assertion }))).await;
    assert_eq!((status, body["factor"].as_str(), body["remember"].as_bool(), body["validForMs"].as_u64()), (StatusCode::OK, Some("passkey"), Some(false), Some(60_000)), "{body}");
    assert_eq!(rig.passkey_rows().await[0].1, 2, "the proof's assertion counts like a sign-in's");
    let (_, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!(whoami["rememberedProofUntil"], Value::Null, "{whoami}");
    // The same assertion again is 401 challenge_unknown: its challenge was used.
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &signed(&cookie), Some(json!({ "assertion": assertion }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("challenge_unknown")), "{body}");
    // A trusted device: whoami answers when it ends.
    let (_, _, options) = rig.call("GET", "/api/v0/prove/options", &rig.cookie_header(&cookie), None).await;
    let remembered = serde_json::to_value(rig.assert_credential(&options, ORIGIN)).unwrap();
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &signed(&cookie), Some(json!({ "assertion": remembered, "remember": true }))).await;
    assert_eq!((status, body["factor"].as_str(), body["remember"].as_bool(), body["validForMs"].as_u64()), (StatusCode::OK, Some("passkey"), Some(true), Some(dsh_remote_hub::proofs::TRUSTED_WINDOW_MS)), "{body}");
    let (_, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert!(whoami["rememberedProofUntil"].is_u64(), "{whoami}");
    // Another session's challenge is not this one's: a second sign-in takes options, the first
    // session's assertion for them is refused (and leaves them to their session), and the second
    // session proves with them.
    let sign_in = rig.sign_in_options().await;
    let (status, headers, body) = rig.verify(&rig.assert_credential(&sign_in, ORIGIN), false).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let cookie2 = cookie_value(&headers);
    let (_, _, options) = rig.call("GET", "/api/v0/prove/options", &rig.cookie_header(&cookie2), None).await;
    let stray = serde_json::to_value(rig.assert_credential(&options, ORIGIN)).unwrap();
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &signed(&cookie), Some(json!({ "assertion": stray }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::UNAUTHORIZED, Some("challenge_unknown")), "bound to the other session: {body}");
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &signed(&cookie2), Some(json!({ "assertion": stray }))).await;
    assert_eq!((status, body["factor"].as_str()), (StatusCode::OK, Some("passkey")), "their own challenge still proves: {body}");
    // Without a passkey the options are 409 no_passkey (two-step sign-in on, nothing to offer)
    // and a code proves that account; with no second factor at all the prove routes stay locked.
    let other = format!("{}-other", rig.name);
    rig.accounts.add(&other).await.expect("add a second account");
    rig.accounts.set_password(&other, PASSWORD).await.expect("its password");
    let (status, headers, body) = rig.call("POST", "/api/v0/login", &rig.csrf(), Some(json!({ "account": other, "password": PASSWORD }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let other_cookie = cookie_value(&headers);
    let (_, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&other_cookie), None).await;
    assert_eq!(whoami["signInProofUntil"], Value::Null, "a password alone proves nothing: {whoami}");
    let (status, _, body) = rig.call("GET", "/api/v0/prove/options", &rig.cookie_header(&other_cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{body}");
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &signed(&other_cookie), Some(json!({ "code": "000000" }))).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("second_factor_required")), "{body}");
    let other_id: i64 = sqlx::query_scalar("SELECT id FROM accounts WHERE name = $1").bind(&other).fetch_one(&rig.admin).await.unwrap();
    let setup = rig.accounts.totp_setup(other_id).await.expect("a pending secret");
    rig.accounts.totp_verify(other_id, &totp::code(&setup.secret, rig.now.load(Ordering::SeqCst)).expect("the secret is base32")).await.expect("two-step sign-in on");
    let (status, _, body) = rig.call("GET", "/api/v0/prove/options", &rig.cookie_header(&other_cookie), None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("no_passkey")), "{body}");
    rig.advance_ms(totp::STEP_MS);
    let code = totp::code(&setup.secret, rig.now.load(Ordering::SeqCst)).expect("the secret is base32");
    let (status, _, body) = rig.call("POST", "/api/v0/prove", &signed(&other_cookie), Some(json!({ "code": code }))).await;
    assert_eq!((status, body["factor"].as_str()), (StatusCode::OK, Some("totp")), "{body}");
    for table in ["account_invitations", "passkeys", "account_sessions"] {
        sqlx::query(&format!("DELETE FROM {table} WHERE account_id = $1")).bind(other_id).execute(&rig.admin).await.unwrap();
    }
    sqlx::query("DELETE FROM accounts WHERE id = $1").bind(other_id).execute(&rig.admin).await.unwrap();
    rig.cleanup().await;
}

/// An account removes one of its passkeys itself (2026-12-06: several devices mean several
/// passkeys, and a device that is gone must be revocable): `DELETE /api/v0/passkeys/{id}` asks
/// for a single-use proof, answers 404 for a passkey of another account, keeps the last way to
/// sign in (409 `passkey_last` while neither another passkey nor the password with the
/// authenticator app is left), and names the passkey in the audit trail.
#[tokio::test]
async fn an_account_removes_one_of_its_passkeys_after_a_proof() {
    let Some(rig) = rig("passkey-remove", 2100).await else { return };
    let created = rig.accounts.add(&rig.name).await.expect("add the account");
    let first = rig.create(&rig.register_options(&created.invitation.token).await, ORIGIN);
    assert_eq!(rig.register(&created.invitation.token, "Soft passkey", &first).await.0, StatusCode::NO_CONTENT);
    let second_token = rig.accounts.invite_with(&rig.name, "test", passkeys::InvitationMethod::Passkey).await.expect("a second invitation").invitation.token;
    let second = rig.create(&rig.register_options(&second_token).await, ORIGIN);
    assert_eq!(rig.register(&second_token, "Second", &second).await.0, StatusCode::NO_CONTENT);
    // Signed in with a passkey, the account sees both.
    let options = rig.sign_in_options().await;
    let (status, headers, body) = rig.verify(&rig.assert_credential(&options, ORIGIN), false).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let cookie = cookie_value(&headers);
    let (_, _, list) = rig.call("GET", "/api/v0/passkeys", &rig.cookie_header(&cookie), None).await;
    let names: Vec<&str> = list["passkeys"].as_array().expect("the list").iter().map(|passkey| passkey["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Soft passkey", "Second"], "{list}");
    let ids: Vec<i64> = list["passkeys"].as_array().unwrap().iter().map(|passkey| passkey["id"].as_i64().unwrap()).collect();
    let mut signed = rig.csrf();
    signed.extend(rig.cookie_header(&cookie));
    // Without a proof nothing goes.
    let (status, _, body) = rig.call("DELETE", &format!("/api/v0/passkeys/{}", ids[1]), &signed, None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("proof_required")), "{body}");
    assert_eq!(rig.passkey_rows().await.len(), 2);
    // With one: gone, and the audit trail names the passkey.
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("DELETE", &format!("/api/v0/passkeys/{}", ids[1]), &signed, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(rig.passkey_rows().await.iter().map(|(name, _, _)| name.as_str()).collect::<Vec<_>>(), ["Soft passkey"]);
    let audited: Vec<(String, Value)> = sqlx::query_as("SELECT kind, detail FROM audit_events WHERE subject_account_id = (SELECT id FROM accounts WHERE name = $1) AND kind = 'passkey.removed'").bind(&rig.name).fetch_all(&rig.admin).await.unwrap();
    assert_eq!(audited, [("passkey.removed".to_owned(), json!({ "passkey": "Second" }))]);
    // A passkey of another account is not found (the proof is spent all the same).
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("DELETE", "/api/v0/passkeys/9223372036854775807", &signed, None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")), "{body}");
    // The last passkey stays while the account has no other way in, with or without a password...
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("DELETE", &format!("/api/v0/passkeys/{}", ids[0]), &signed, None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("passkey_last")), "{body}");
    rig.accounts.set_password(&rig.name, PASSWORD).await.expect("the password");
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("DELETE", &format!("/api/v0/passkeys/{}", ids[0]), &signed, None).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("passkey_last")), "a password alone is no second factor: {body}");
    assert_eq!(rig.passkey_rows().await.len(), 1);
    // ... and goes once the authenticator app is on with the password.
    rig.totp_on().await;
    rig.prove_with_passkey(&cookie).await;
    let (status, _, body) = rig.call("DELETE", &format!("/api/v0/passkeys/{}", ids[0]), &signed, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(rig.passkey_rows().await.is_empty());
    let (_, _, whoami) = rig.call("GET", "/api/v0/whoami", &rig.cookie_header(&cookie), None).await;
    assert_eq!((whoami["passkeys"].as_u64(), whoami["secondFactorOn"].as_bool()), (Some(0), Some(true)), "the authenticator app keeps the account unlocked: {whoami}");
    rig.cleanup().await;
}
