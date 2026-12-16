//! Cookie sessions of Hub accounts: the `drc_session` cookie, its row in
//! `account_sessions`, and the SQL that mints, looks up, lists, revokes and prunes the rows.
//! A session is the web client's cookie and nothing else: there is no token login of a
//! `plugin` or `cli` client and no device row a session binds (owner decision of 2026-12-05,
//! `docs/implement/hub-admin-2026-12-05.md`).
//!
//! The cookie value is 256 bits from the OS CSPRNG, base64url without padding (43 characters).
//! Only its SHA-256 is stored: a row is looked up by that hash and answers only while it is
//! neither revoked nor expired and its account is not disabled. Nothing here logs a value.
//! `Secure` is set only when the Hub's public origin is https (TLS ends at the proxy); the
//! cookie is always `HttpOnly` and `SameSite=Strict`, host-only (no `Domain`).
//!
//! Since 2026-12-16 a row also carries what the account needs to tell its sessions apart and to
//! trust one of them (`0006_session_trust.sql`, `docs/implement/hub-trusted-device-2026-12-16.md`):
//! the address of the sign-in, the latest address a request came from, and the trusted device
//! ([`proofs::Trust`]) - the remembered proof, which lives here and not in the Hub's memory, so a
//! Hub restart does not ask again. A session a device is trusted on lives until the trust ends
//! and then the regular twelve hours ([`carried_until`]), unless it already ends later.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::PgPool;

use crate::store::StoreError;

/// The cookie name of a Hub account session on an `http` public origin.
pub const COOKIE_NAME: &str = "drc_session";
/// The cookie name on an `https` public origin (review fix of 2026-12-02): the `__Host-` prefix,
/// which a browser accepts only with `Secure`, `Path=/` and no `Domain`, so the cookie is bound
/// to the origin's exact host and no sibling subdomain can set or shadow it.
pub const COOKIE_NAME_SECURE: &str = "__Host-drc_session";

/// The cookie name of a public origin that is (`true`) or is not (`false`) https.
pub fn cookie_name(secure: bool) -> &'static str {
    if secure { COOKIE_NAME_SECURE } else { COOKIE_NAME }
}
/// Random bytes of a cookie value.
const TOKEN_BYTES: usize = 32;
/// A login lasts this long without "Keep me signed in" (owner decision 2026-12-02).
pub const SESSION_HOURS: u64 = 12;
/// With "Keep me signed in".
pub const SESSION_KEEP_DAYS: u64 = 30;
/// Characters of the User-Agent kept with a session row.
const CLIENT_MAX_CHARS: usize = 200;
/// `last_seen_at` of a live session moves at most this often.
const TOUCH_INTERVAL_MS: u64 = 60_000;

/// How long a login lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifetime {
    /// 12 hours.
    Regular,
    /// 30 days ("Keep me signed in").
    Kept,
}

impl Lifetime {
    pub fn from_keep(keep: bool) -> Self {
        if keep {
            Lifetime::Kept
        } else {
            Lifetime::Regular
        }
    }

    /// The cookie's `Max-Age` and the row's validity, in seconds.
    pub fn max_age_secs(self) -> u64 {
        match self {
            Lifetime::Regular => SESSION_HOURS * 3600,
            Lifetime::Kept => SESSION_KEEP_DAYS * 24 * 3600,
        }
    }
}

/// A session about to be stored (the hash, never the value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSession {
    pub token_hash: [u8; 32],
    pub account_id: i64,
    /// ms since the epoch.
    pub expires_at_ms: u64,
    pub lifetime: Lifetime,
}

/// One row of `account_sessions` as it is listed: by the administrator (`account sessions`), or
/// by the account itself for its live ones (2026-12-16, the Sessions card).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    /// Hex of the token hash, for the administrator to name the row, and the id the account
    /// ends its own session by.
    #[serde(rename = "id")]
    pub token_hash: String,
    pub client: Option<String>,
    /// The address of the sign-in, and the latest one a request of the session came from
    /// (2026-12-16); `None` for a row that predates them.
    pub sign_in_ip: Option<String>,
    pub last_ip: Option<String>,
    pub created_at_ms: i64,
    pub last_seen_at_ms: i64,
    pub expires_at_ms: i64,
    pub revoked_at_ms: Option<i64>,
    /// When the trusted device's trust ends; `None` while the session has none (2026-12-16).
    pub trusted_until_ms: Option<i64>,
}

/// What a valid cookie resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSession {
    pub account_id: i64,
    pub account: String,
    /// ms since the epoch.
    pub expires_at_ms: u64,
    /// Two-step sign-in (TOTP) is on for the account, read with the session. With `passkeys`
    /// it decides the lock of the owner's rules of 2026-12-03 (19:37, widened at 20:35): the
    /// account needs one of the two before it pairs, lists, opens or revokes anything.
    pub totp_enabled: bool,
    /// The account's registered passkeys, counted with the session (the lock's other factor).
    pub passkeys: i64,
    /// The account administers the Hub's accounts (`accounts.is_admin`, 2026-12-05), read with
    /// the session so a change applies at the next request.
    pub admin: bool,
    /// The device the account asked to trust on this session (2026-12-16): until when, and from
    /// which address. Kept with the row, so a Hub restart does not ask again.
    pub trust: Option<crate::proofs::Trust>,
}

impl LiveSession {
    /// When the trust of this session ends, while it covers `ip` at `now_ms`; `None` without a
    /// trust, once it ended, or from another address.
    pub fn trusted_until(&self, ip: std::net::IpAddr, now_ms: u64) -> Option<u64> {
        self.trust.filter(|trust| trust.covers(ip, now_ms)).map(|trust| trust.until_ms)
    }

    /// Whether a second factor is on for the account: the authenticator app, or a registered
    /// passkey (the owner's rule of 2026-12-03 20:35: either unlocks, both off lock).
    pub fn second_factor_on(&self) -> bool {
        self.totp_enabled || self.passkeys > 0
    }
}

/// A fresh cookie value: 256 random bits, base64url without padding.
pub fn new_cookie_value() -> String {
    let mut bytes = [0u8; TOKEN_BYTES];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// SHA-256 of a cookie value: the only form of it that is stored.
pub fn token_hash(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

/// Whether `value` has the shape of a cookie value the Hub mints (an early, cheap refusal of
/// junk before any database round trip).
pub fn looks_like_cookie_value(value: &str) -> bool {
    value.len() == 43 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `Set-Cookie` of a fresh login.
pub fn set_cookie(value: &str, lifetime: Lifetime, secure: bool) -> String {
    let mut header = format!("{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}", cookie_name(secure), lifetime.max_age_secs());
    if secure {
        header.push_str("; Secure");
    }
    header
}

/// `Set-Cookie` of a session that lasts until `expires_at_ms`: a fresh login, or a session a
/// trusted device carries on (the same value under the same name, with the longer `Max-Age`).
pub fn set_cookie_until(value: &str, expires_at_ms: u64, now_ms: u64, secure: bool) -> String {
    let max_age = expires_at_ms.saturating_sub(now_ms) / 1000;
    let mut header = format!("{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}", cookie_name(secure), max_age);
    if secure {
        header.push_str("; Secure");
    }
    header
}

/// Until when a session a device was trusted on lives: the trust's end and then the regular
/// login ([`SESSION_HOURS`]), so the next Open after the trust asks for a proof - and may trust
/// again - instead of a sign-in.
pub fn carried_until(trusted_until_ms: u64) -> u64 {
    trusted_until_ms + SESSION_HOURS * 3600_000
}

/// `Set-Cookie` that clears the cookie (logout, or an invalid cookie on a read).
pub fn clear_cookie(secure: bool) -> String {
    format!("{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT{}", cookie_name(secure), if secure { "; Secure" } else { "" })
}

/// The session cookie's value in a `Cookie` header, under either name (`__Host-drc_session` of an
/// https origin first, then `drc_session`), when it carries a well-formed one.
pub fn cookie_value(cookie_header: &str) -> Option<String> {
    // The first well-formed value under one name, whatever the order of the parts.
    let under = |name: &str| cookie_header.split(';').filter_map(|part| part.trim().strip_prefix(name).and_then(|rest| rest.strip_prefix('='))).find(|value| looks_like_cookie_value(value)).map(str::to_owned);
    under(COOKIE_NAME_SECURE).or_else(|| under(COOKIE_NAME))
}

/// Store a minted session. `client` is the User-Agent excerpt and `ip` the address of the
/// sign-in (2026-12-16: the account tells its sessions apart by them); the latest address starts
/// as the same one, the sign-in being the first request seen from it (`lookup` moves it later).
pub async fn insert(conn: &mut sqlx::PgConnection, session: &NewSession, client: Option<&str>, ip: std::net::IpAddr) -> Result<(), StoreError> {
    let client = client.map(|c| c.chars().take(CLIENT_MAX_CHARS).collect::<String>());
    sqlx::query("INSERT INTO account_sessions (token_hash, account_id, client, expires_at, sign_in_ip, last_ip) VALUES ($1, $2, $3, to_timestamp($4::double precision / 1000.0), $5, $5)")
        .bind(session.token_hash.as_slice())
        .bind(session.account_id)
        .bind(client)
        .bind(session.expires_at_ms as i64)
        .bind(ip.to_string())
        .execute(conn)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(())
}

/// Resolve a cookie hash to its live session (not revoked, not expired at `now_ms`, account
/// not disabled), moving `last_seen_at` at most once a minute, and `last_ip` with it when the
/// caller knows the address the request came from (`ip`). The account's two-step sign-in and
/// administrator flags come from the same row of `accounts` and its passkey count from
/// `passkeys`, so every resolution sees a change at once. The trusted device comes with the row.
pub async fn lookup(pool: &PgPool, hash: &[u8; 32], now_ms: u64, ip: Option<std::net::IpAddr>) -> Result<Option<LiveSession>, StoreError> {
    let row: Option<(i64, String, i64, bool, i64, bool, Option<String>, Option<i64>)> = sqlx::query_as(
        "WITH hit AS (
             SELECT s.token_hash, s.account_id, a.name, a.totp_enabled, a.is_admin, s.trusted_ip,
                    (SELECT count(*) FROM passkeys p WHERE p.account_id = s.account_id)::bigint AS passkeys,
                    floor(extract(epoch FROM s.expires_at) * 1000)::bigint AS expires_ms,
                    floor(extract(epoch FROM s.trusted_until) * 1000)::bigint AS trusted_ms
             FROM account_sessions s
             JOIN accounts a ON a.id = s.account_id
             WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND a.disabled_at IS NULL
               AND s.expires_at > to_timestamp($2::double precision / 1000.0)),
          touched AS (
             UPDATE account_sessions SET last_seen_at = now(), last_ip = COALESCE($4::text, last_ip)
             WHERE token_hash = (SELECT token_hash FROM hit) AND last_seen_at < now() - make_interval(secs => $3)
             RETURNING 1)
          SELECT account_id, name, expires_ms, totp_enabled, passkeys, is_admin, trusted_ip, trusted_ms FROM hit",
    )
    .bind(hash.as_slice())
    .bind(now_ms as i64)
    .bind(TOUCH_INTERVAL_MS as f64 / 1000.0)
    .bind(ip.map(|ip| ip.to_string()))
    .fetch_optional(pool)
    .await
    .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(row.map(|(account_id, account, expires_ms, totp_enabled, passkeys, admin, trusted_ip, trusted_ms)| LiveSession {
        account_id,
        account,
        expires_at_ms: expires_ms.max(0) as u64,
        totp_enabled,
        passkeys,
        admin,
        trust: trust_of(trusted_ip, trusted_ms),
    }))
}

/// The trusted device of a row from what it stores: `None` without both an address and an end
/// (a row that has neither yet, or an address that does not parse: never trusted then).
fn trust_of(trusted_ip: Option<String>, trusted_until_ms: Option<i64>) -> Option<crate::proofs::Trust> {
    let ip = trusted_ip?.parse().ok()?;
    let until_ms = trusted_until_ms?;
    Some(crate::proofs::Trust { ip, until_ms: until_ms.max(0) as u64 })
}

/// Revoke one session; `false` when no live row carried the hash.
pub async fn revoke(pool: &PgPool, hash: &[u8; 32]) -> Result<bool, StoreError> {
    let done = sqlx::query("UPDATE account_sessions SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL")
        .bind(hash.as_slice())
        .execute(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?
        .rows_affected();
    Ok(done == 1)
}

/// Trust the device of the live session `hash` (2026-12-16: the remembered proof): the trust
/// covers `ip` until `trusted_until_ms`, and the session lives at least until
/// [`carried_until`] of that instant. Answers the session's end; `None` when no live row
/// carried the hash.
pub async fn trust(pool: &PgPool, hash: &[u8; 32], ip: std::net::IpAddr, trusted_until_ms: u64, now_ms: u64) -> Result<Option<u64>, StoreError> {
    let row: Option<i64> = sqlx::query_scalar(
        "UPDATE account_sessions \
            SET trusted_until = to_timestamp($2::double precision / 1000.0), trusted_ip = $3, last_ip = $3, \
                expires_at = GREATEST(expires_at, to_timestamp($4::double precision / 1000.0)) \
          WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > to_timestamp($5::double precision / 1000.0) \
          RETURNING floor(extract(epoch FROM expires_at) * 1000)::bigint",
    )
    .bind(hash.as_slice())
    .bind(trusted_until_ms as i64)
    .bind(ip.to_string())
    .bind(carried_until(trusted_until_ms) as i64)
    .bind(now_ms as i64)
    .fetch_optional(pool)
    .await
    .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(row.map(|expires| expires.max(0) as u64))
}

/// End the session `hash` of the account `account_id`, from the account's own list (2026-12-16):
/// what [`revoke`] does, for one account's live sessions only (an expired row that waits for
/// the pruning is ended already); `false` when no live row of that account carried the hash.
pub async fn revoke_of(pool: &PgPool, account_id: i64, hash: &[u8; 32]) -> Result<bool, StoreError> {
    let done = sqlx::query("UPDATE account_sessions SET revoked_at = now() WHERE token_hash = $1 AND account_id = $2 AND revoked_at IS NULL AND expires_at > now()")
        .bind(hash.as_slice())
        .bind(account_id)
        .execute(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?
        .rows_affected();
    Ok(done == 1)
}

/// End every live session of the account `account_id` but `keep` (2026-12-16, later the same
/// day): [`revoke_of`] for all of them at once, each of them live as there. The hashes ended.
pub async fn revoke_others_of(pool: &PgPool, account_id: i64, keep: &[u8; 32]) -> Result<Vec<[u8; 32]>, StoreError> {
    let ended: Vec<Vec<u8>> = sqlx::query_scalar("UPDATE account_sessions SET revoked_at = now() WHERE account_id = $1 AND token_hash <> $2 AND revoked_at IS NULL AND expires_at > now() RETURNING token_hash")
        .bind(account_id)
        .bind(keep.as_slice())
        .fetch_all(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(ended.into_iter().filter_map(|hash| <[u8; 32]>::try_from(hash.as_slice()).ok()).collect())
}

/// Every session row of an account, newest first: all of them for the administrator's
/// `account sessions` (the revoked ones too, until pruned), or the live ones only (`live_only`:
/// neither revoked nor expired at `now_ms`; the account's own list, 2026-12-16).
pub async fn list(pool: &PgPool, account_id: i64, live_only: bool, now_ms: u64) -> Result<Vec<SessionRow>, StoreError> {
    let rows: Vec<(Vec<u8>, Option<String>, Option<String>, Option<String>, i64, i64, i64, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT token_hash, client, sign_in_ip, last_ip, \
                floor(extract(epoch FROM created_at) * 1000)::bigint, floor(extract(epoch FROM last_seen_at) * 1000)::bigint, \
                floor(extract(epoch FROM expires_at) * 1000)::bigint, floor(extract(epoch FROM revoked_at) * 1000)::bigint, \
                floor(extract(epoch FROM trusted_until) * 1000)::bigint \
           FROM account_sessions \
          WHERE account_id = $1 AND (NOT $2::boolean OR (revoked_at IS NULL AND expires_at > to_timestamp($3::double precision / 1000.0))) \
          ORDER BY created_at DESC, token_hash",
    )
    .bind(account_id)
    .bind(live_only)
    .bind(now_ms as i64)
    .fetch_all(pool)
    .await
    .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|(hash, client, sign_in_ip, last_ip, created, seen, expires, revoked, trusted)| SessionRow {
            token_hash: hex(&hash),
            client,
            sign_in_ip,
            last_ip,
            created_at_ms: created,
            last_seen_at_ms: seen,
            expires_at_ms: expires,
            revoked_at_ms: revoked,
            trusted_until_ms: trusted,
        })
        .collect())
}

/// Delete the rows that have been dead (expired or revoked) since before `before_ms`; returns
/// their number. LEAST ignores NULL, so a live-looking row that was revoked counts from its
/// revocation.
pub async fn prune(pool: &PgPool, before_ms: u64) -> Result<u64, StoreError> {
    let deleted = sqlx::query("DELETE FROM account_sessions WHERE LEAST(expires_at, revoked_at) < to_timestamp($1::double precision / 1000.0)")
        .bind(before_ms as i64)
        .execute(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?
        .rows_affected();
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_values_are_43_base64url_chars_and_hash_to_32_bytes() {
        let a = new_cookie_value();
        let b = new_cookie_value();
        assert_ne!(a, b);
        assert!(looks_like_cookie_value(&a) && looks_like_cookie_value(&b), "{a}");
        assert!(!looks_like_cookie_value("short"));
        assert_eq!(token_hash(&a).len(), 32);
        assert_eq!(token_hash("abc"), <[u8; 32]>::try_from(Sha256::digest(b"abc").as_slice()).unwrap());
    }

    /// A trusted device carries its session on: the cookie is sent again with the longer life
    /// (the trust's end and then twelve hours), and a row is trusted only with an address and an end.
    #[test]
    fn a_trust_carries_the_cookie_on_and_reads_back_only_whole() {
        let value = new_cookie_value();
        let trusted_until = 1_700_000_000_000;
        assert_eq!(carried_until(trusted_until), trusted_until + 12 * 3600_000);
        let plain = set_cookie_until(&value, carried_until(trusted_until), trusted_until, false);
        assert_eq!(plain, format!("drc_session={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}", 12 * 3600), "the life left: the trust's end and then the twelve hours");
        let tls = set_cookie_until(&value, 1_000, 4_000, true);
        assert!(tls.ends_with("; Max-Age=0; Secure"), "a session that already ended: nothing left {tls}");
        let home: std::net::IpAddr = "192.0.2.1".parse().unwrap();
        assert_eq!(trust_of(Some("192.0.2.1".to_owned()), Some(5)), Some(crate::proofs::Trust { ip: home, until_ms: 5 }));
        assert_eq!(trust_of(None, Some(5)), None);
        assert_eq!(trust_of(Some("192.0.2.1".to_owned()), None), None);
        assert_eq!(trust_of(Some("not an address".to_owned()), Some(5)), None, "an address that does not parse is never trusted");
    }

    #[test]
    fn set_cookie_carries_the_attributes_and_secure_only_for_https() {
        let value = new_cookie_value();
        let plain = set_cookie(&value, Lifetime::Regular, false);
        assert_eq!(plain, format!("drc_session={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age=43200"));
        let tls = set_cookie(&value, Lifetime::Kept, true);
        // An https origin names the cookie __Host-drc_session (Secure, Path=/, no Domain are the prefix's rules).
        assert_eq!(tls, format!("__Host-drc_session={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000; Secure"));
        assert_eq!(cookie_name(true), COOKIE_NAME_SECURE);
        assert_eq!(cookie_name(false), COOKIE_NAME);
        assert_eq!(clear_cookie(false), "drc_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(clear_cookie(true), "__Host-drc_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Secure");
    }

    #[test]
    fn cookie_header_parsing_takes_only_a_well_formed_value() {
        assert_eq!(cookie_value("other=1; drc_session=abc; x=y").as_deref(), None, "a malformed value is ignored");
        let value = new_cookie_value();
        assert_eq!(cookie_value(&format!("a=b; {COOKIE_NAME}={value}; c=d")).as_deref(), Some(value.as_str()));
        assert_eq!(cookie_value(&format!("{COOKIE_NAME}={value}")).as_deref(), Some(value.as_str()));
        // The https name reads back the same, and wins when a header carries both.
        assert_eq!(cookie_value(&format!("{COOKIE_NAME_SECURE}={value}")).as_deref(), Some(value.as_str()));
        let other = new_cookie_value();
        assert_eq!(cookie_value(&format!("{COOKIE_NAME}={other}; {COOKIE_NAME_SECURE}={value}")).as_deref(), Some(value.as_str()));
        assert_eq!(cookie_value("drc_sessionx=1"), None);
        assert_eq!(cookie_value("x__Host-drc_session=1"), None);
        assert_eq!(cookie_value(""), None);
    }

    #[test]
    fn lifetimes_match_the_owner_decision() {
        assert_eq!(Lifetime::from_keep(false).max_age_secs(), 12 * 3600);
        assert_eq!(Lifetime::from_keep(true).max_age_secs(), 30 * 24 * 3600);
    }
}
