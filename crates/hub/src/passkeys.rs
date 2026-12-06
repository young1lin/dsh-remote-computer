//! Hub passkeys and invitations: the rows of
//! `passkeys` (one per credential an account registered on the web) and `account_invitations`
//! (one-time, hashed, 15 minutes), and the SQL behind them. The WebAuthn protocol is in
//! [`crate::webauthn`], the account-level functions in [`crate::accounts`], the routes in
//! [`crate::router`]. Migration 0007 creates both tables.
//!
//! Rules:
//! - A credential id is unique across all accounts: a passkey belongs to exactly one account.
//! - A passkey name is unique per account (case-blind), so a second registration on the same
//!   authenticator for the same account under a known name is refused as `passkey_name_taken`.
//! - The signature counter must grow at every assertion ([`crate::webauthn`] checks it with the
//!   crate); the row keeps the last value seen and the backup flags the authenticator reported.
//! - An invitation is consumed by one UPDATE that requires the live row (not used, not expired)
//!   of that account: a second use, a use after expiry, or a use for another account matches
//!   nothing and is refused as `invitation_invalid`. The token is stored hashed only.

use serde::Serialize;
use sqlx::postgres::PgPool;
use webauthn_rs_core::proto::COSEKey;

use crate::store::StoreError;

/// How long an invitation may be used (design: 15 minutes).
pub const INVITATION_LIFETIME_MS: u64 = 15 * 60_000;
/// Largest passkey name the register route accepts (characters).
pub const MAX_NAME_CHARS: usize = 64;

/// A passkey about to be stored: the crate's credential (JSON) and its readable parts.
#[derive(Debug, Clone)]
pub struct NewPasskey {
    pub account_id: i64,
    pub credential_id: Vec<u8>,
    pub credential: serde_json::Value,
    pub public_key: COSEKey,
    pub sign_count: i64,
    pub algorithm: String,
    pub transports: Vec<String>,
    pub user_verified: bool,
    pub backup_eligible: bool,
    pub backup_state: bool,
    pub name: String,
}

/// One row of `passkeys`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyRow {
    pub id: i64,
    pub account_id: i64,
    pub credential_id: Vec<u8>,
    /// The crate's credential as registered (re-read for every verification).
    pub credential: serde_json::Value,
    pub public_key: COSEKey,
    pub sign_count: i64,
    pub algorithm: String,
    pub transports: Vec<String>,
    pub user_verified: bool,
    pub backup_eligible: bool,
    pub backup_state: bool,
    pub name: String,
    pub created_at_ms: i64,
    pub last_used_at_ms: i64,
}

/// A passkey as the signed-in account sees it (no key material).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeySummary {
    pub id: i64,
    pub name: String,
    pub algorithm: String,
    pub created_at_ms: i64,
    pub last_used_at_ms: i64,
}

/// An invitation as it is handed out: the token once (for the URL), with its expiry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub token: String,
    /// ms since the epoch.
    pub expires_at_ms: u64,
}

/// Every refusal of the passkey store, with its HTTP mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasskeyError {
    /// The request shape is wrong (name, token, credential).
    Invalid(String),
    /// No such live row (invitation, passkey or account).
    NotFound,
    /// The invitation is unknown, used, expired or issued for another account (one answer).
    InvitationInvalid,
    /// The credential id or the name exists already for this account.
    Exists,
    /// The account has no passkey (nothing to prove with, none to offer).
    NoPasskey,
    /// The Hub runs without PostgreSQL; passkeys need it.
    Unavailable,
    Database(String),
}

impl PasskeyError {
    pub fn status(&self) -> u16 {
        match self {
            PasskeyError::Invalid(_) => 400,
            PasskeyError::NotFound => 404,
            PasskeyError::InvitationInvalid => 403,
            PasskeyError::Exists => 409,
            PasskeyError::NoPasskey => 409,
            PasskeyError::Unavailable => 503,
            PasskeyError::Database(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            PasskeyError::Invalid(_) => "invalid_request",
            PasskeyError::NotFound => "not_found",
            PasskeyError::InvitationInvalid => "invitation_invalid",
            PasskeyError::Exists => "passkey_exists",
            PasskeyError::NoPasskey => "no_passkey",
            PasskeyError::Unavailable => "passkeys_unavailable",
            PasskeyError::Database(_) => "internal",
        }
    }

    pub fn message(&self) -> String {
        match self {
            PasskeyError::Invalid(m) => m.clone(),
            PasskeyError::NotFound => "No such passkey".into(),
            PasskeyError::InvitationInvalid => "The invitation is unknown, used, expired or issued for another account".into(),
            PasskeyError::Exists => "A passkey with this credential or name exists for the account".into(),
            PasskeyError::NoPasskey => "This account has no passkey; enter an authenticator code instead".into(),
            PasskeyError::Unavailable => "Passkeys need PostgreSQL (DRC_PG_URL); this Hub runs in memory".into(),
            PasskeyError::Database(_) => "Database error".into(),
        }
    }
}

impl From<sqlx::Error> for PasskeyError {
    fn from(error: sqlx::Error) -> Self {
        PasskeyError::Database(error.to_string())
    }
}

impl From<StoreError> for PasskeyError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Connect(m) | StoreError::Database(m) => PasskeyError::Database(m),
        }
    }
}

/// Whether a passkey name is acceptable: 1-64 characters, no control characters, not only
/// blanks.
pub fn valid_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty() && name.chars().count() <= MAX_NAME_CHARS && !name.chars().any(char::is_control)
}

const COLUMNS: &str = "id, account_id, credential_id, credential, public_key, sign_count, algorithm, transports, user_verified, backup_eligible, backup_state, name, \
     floor(extract(epoch FROM created_at) * 1000)::bigint, floor(extract(epoch FROM last_used_at) * 1000)::bigint";

type Row = (i64, i64, Vec<u8>, serde_json::Value, serde_json::Value, i64, String, serde_json::Value, bool, bool, bool, String, i64, i64);

fn to_row(row: Row) -> Result<PasskeyRow, StoreError> {
    let (id, account_id, credential_id, credential, public_key, sign_count, algorithm, transports, user_verified, backup_eligible, backup_state, name, created_at_ms, last_used_at_ms) = row;
    let decode = |what: &str, e: serde_json::Error| StoreError::Database(format!("{what}: {e}"));
    Ok(PasskeyRow {
        id,
        account_id,
        credential_id,
        credential,
        public_key: serde_json::from_value(public_key).map_err(|e| decode("passkey public_key", e))?,
        sign_count,
        algorithm,
        transports: serde_json::from_value(transports).unwrap_or_default(),
        user_verified,
        backup_eligible,
        backup_state,
        name,
        created_at_ms,
        last_used_at_ms,
    })
}

/// Store a registered passkey; `Exists` when the credential id or the account's name is taken.
pub async fn insert(pool: &PgPool, passkey: &NewPasskey) -> Result<PasskeyRow, PasskeyError> {
    let public_key = serde_json::to_value(&passkey.public_key).map_err(|e| PasskeyError::Database(format!("public_key: {e}")))?;
    let transports = serde_json::to_value(&passkey.transports).map_err(|e| PasskeyError::Database(format!("transports: {e}")))?;
    let row: Row = sqlx::query_as(&format!(
        "INSERT INTO passkeys (account_id, credential_id, credential, public_key, sign_count, algorithm, transports, user_verified, backup_eligible, backup_state, name) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING {COLUMNS}"
    ))
    .bind(passkey.account_id)
    .bind(passkey.credential_id.as_slice())
    .bind(&passkey.credential)
    .bind(public_key)
    .bind(passkey.sign_count)
    .bind(&passkey.algorithm)
    .bind(transports)
    .bind(passkey.user_verified)
    .bind(passkey.backup_eligible)
    .bind(passkey.backup_state)
    .bind(&passkey.name)
    .fetch_one(pool)
    .await
    .map_err(|e| match e.as_database_error().filter(|d| d.is_unique_violation()) {
        Some(_) => PasskeyError::Exists,
        None => StoreError::Database(e.to_string()).into(),
    })?;
    to_row(row).map_err(PasskeyError::from)
}

/// Every passkey, oldest first (the soft-authenticator test policy's allow-list sign-in offers
/// them all: a real authenticator needs no list for that).
pub async fn every(pool: &PgPool) -> Result<Vec<PasskeyRow>, PasskeyError> {
    let rows: Vec<Row> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM passkeys ORDER BY id LIMIT 256")).fetch_all(pool).await?;
    rows.into_iter().map(to_row).collect::<Result<_, _>>().map_err(PasskeyError::from)
}

/// The passkeys of an account, oldest first.
pub async fn list(pool: &PgPool, account_id: i64) -> Result<Vec<PasskeyRow>, PasskeyError> {
    let rows: Vec<Row> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM passkeys WHERE account_id = $1 ORDER BY id")).bind(account_id).fetch_all(pool).await?;
    rows.into_iter().map(to_row).collect::<Result<_, _>>().map_err(PasskeyError::from)
}

/// The passkey with this credential id, if any.
pub async fn by_credential_id(pool: &PgPool, credential_id: &[u8]) -> Result<Option<PasskeyRow>, PasskeyError> {
    let row: Option<Row> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM passkeys WHERE credential_id = $1")).bind(credential_id).fetch_optional(pool).await?;
    row.map(to_row).transpose().map_err(PasskeyError::from)
}

/// Record a successful assertion: the counter and the backup flags the authenticator reported
/// now, and the time of use.
pub async fn record_sign_in(pool: &PgPool, id: i64, sign_count: i64, backup_eligible: bool, backup_state: bool, now_ms: u64) -> Result<(), PasskeyError> {
    sqlx::query(
        "UPDATE passkeys SET sign_count = $2, backup_eligible = $3, backup_state = $4, \
         credential = jsonb_set(jsonb_set(jsonb_set(credential, '{cred,counter}', to_jsonb($2::bigint)), '{cred,backup_eligible}', to_jsonb($3::boolean)), '{cred,backup_state}', to_jsonb($4::boolean)), \
         last_used_at = to_timestamp($5::double precision / 1000.0) WHERE id = $1",
    )
        .bind(id)
        .bind(sign_count)
        .bind(backup_eligible)
        .bind(backup_state)
        .bind(now_ms as i64)
        .execute(pool)
        .await?;
    Ok(())
}

/// Remove a passkey of the account (`false` when the account has no such passkey). An account
/// keeps at least one passkey unless the caller allows otherwise; the route enforces that rule.
pub async fn delete(pool: &PgPool, account_id: i64, id: i64) -> Result<bool, PasskeyError> {
    let deleted = sqlx::query("DELETE FROM passkeys WHERE id = $1 AND account_id = $2").bind(id).bind(account_id).execute(pool).await?.rows_affected();
    Ok(deleted > 0)
}

impl PasskeyRow {
    pub fn summary(&self) -> PasskeySummary {
        PasskeySummary { id: self.id, name: self.name.clone(), algorithm: self.algorithm.clone(), created_at_ms: self.created_at_ms, last_used_at_ms: self.last_used_at_ms }
    }
}

/// Issue an invitation for the account: 256 random bits as the token (base64url, 43 characters,
/// returned once), its SHA-256 in the table.
pub async fn issue_invitation(pool: &PgPool, account_id: i64, created_by: &str, now_ms: u64) -> Result<Invitation, PasskeyError> {
    let token = crate::sessions::new_cookie_value();
    let hash = crate::sessions::token_hash(&token);
    let expires_at_ms = now_ms + INVITATION_LIFETIME_MS;
    sqlx::query("INSERT INTO account_invitations (account_id, token_hash, created_by, expires_at) VALUES ($1, $2, $3, to_timestamp($4::double precision / 1000.0))")
        .bind(account_id)
        .bind(hash.as_slice())
        .bind(created_by)
        .bind(expires_at_ms as i64)
        .execute(pool)
        .await?;
    Ok(Invitation { token, expires_at_ms })
}

/// Consume an invitation: the one live row of the account with this token hash gets `used_at`.
/// `InvitationInvalid` when nothing matched (unknown, used, expired or another account's).
pub async fn consume_invitation(pool: &PgPool, account_id: i64, token: &str, now_ms: u64) -> Result<(), PasskeyError> {
    if !crate::sessions::looks_like_cookie_value(token) {
        return Err(PasskeyError::InvitationInvalid);
    }
    let hash = crate::sessions::token_hash(token);
    let updated = sqlx::query(
        "UPDATE account_invitations SET used_at = to_timestamp($3::double precision / 1000.0) \
         WHERE token_hash = $1 AND account_id = $2 AND used_at IS NULL AND expires_at > to_timestamp($3::double precision / 1000.0)",
    )
    .bind(hash.as_slice())
    .bind(account_id)
    .bind(now_ms as i64)
    .execute(pool)
    .await?
    .rows_affected();
    if updated == 1 {
        Ok(())
    } else {
        Err(PasskeyError::InvitationInvalid)
    }
}

/// Whether the account holds a live invitation with this token (the register options step; the
/// finish consumes it).
pub async fn invitation_live(pool: &PgPool, account_id: i64, token: &str, now_ms: u64) -> Result<bool, PasskeyError> {
    if !crate::sessions::looks_like_cookie_value(token) {
        return Ok(false);
    }
    let hash = crate::sessions::token_hash(token);
    let live: Option<i64> = sqlx::query_scalar("SELECT id FROM account_invitations WHERE token_hash = $1 AND account_id = $2 AND used_at IS NULL AND expires_at > to_timestamp($3::double precision / 1000.0)")
        .bind(hash.as_slice())
        .bind(account_id)
        .bind(now_ms as i64)
        .fetch_optional(pool)
        .await?;
    Ok(live.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_errors() {
        assert!(valid_name("ThinkPad") && valid_name("  YubiKey 5 ") && !valid_name("") && !valid_name("   ") && !valid_name("a\nb") && !valid_name(&"n".repeat(65)));
        assert_eq!((PasskeyError::InvitationInvalid.status(), PasskeyError::InvitationInvalid.code()), (403, "invitation_invalid"));
        assert_eq!((PasskeyError::Exists.status(), PasskeyError::Exists.code()), (409, "passkey_exists"));
        assert_eq!(PasskeyError::Unavailable.status(), 503);
        assert_eq!(INVITATION_LIFETIME_MS, 15 * 60_000);
    }
}
