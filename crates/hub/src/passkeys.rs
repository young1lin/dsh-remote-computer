//! Hub passkeys and invitations: the rows of
//! `passkeys` (one per credential an account registered on the web) and `account_invitations`
//! (one-time, hashed, 15 minutes), and the SQL behind them. The WebAuthn protocol is in
//! [`crate::webauthn`], the account-level functions in [`crate::accounts`], the routes in
//! [`crate::router`]. Migration 0001 creates both tables; 0002 gives an invitation its method.
//!
//! Rules:
//! - A credential id is unique across all accounts: a passkey belongs to exactly one account.
//! - A passkey name is unique per account (case-blind), so a second registration on the same
//!   authenticator for the same account under a known name is refused as `passkey_name_taken`.
//! - The signature counter must grow at every assertion ([`crate::webauthn`] checks it with the
//!   crate); the row keeps the last value seen and the backup flags the authenticator reported.
//! - An invitation is consumed by one UPDATE that requires the live row (not used, not expired)
//!   of that account and of its method: a second use, a use after expiry, a use for another
//!   account, or a use for what it was not issued matches nothing and is refused as
//!   `invitation_invalid`. The token is stored hashed only.
//! - The issuer chooses the method per invitation ([`InvitationMethod`]): a passkey one
//!   registers a passkey; a password one ([`crate::accounts::Accounts::password_through_invitation`])
//!   sets the account's password, for a Hub reached at an IP address, where no browser makes a
//!   passkey. Both live 15 minutes and answer once.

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

/// What an invitation lets its holder do (the issuer chooses; 2026-12-06): register a passkey
/// in the browser, or set the account's password at the link. A Hub reached at an IP address has
/// no passkeys, so an invitation there is a password one by default ([`Self::or_default`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InvitationMethod {
    Passkey,
    Password,
}

impl InvitationMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passkey => "passkey",
            Self::Password => "password",
        }
    }

    /// The method asked for, or the one the Hub can use: a passkey where the browsers make them,
    /// else a password.
    pub fn or_default(asked: Option<Self>, passkeys: bool) -> Self {
        asked.unwrap_or(if passkeys { Self::Passkey } else { Self::Password })
    }
}

/// An invitation as it is handed out: the token once (for the URL), with its expiry and its method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub token: String,
    /// ms since the epoch.
    pub expires_at_ms: u64,
    pub method: InvitationMethod,
}

/// A live invitation as the store reads it for the page that opens the link: what it lets its
/// holder do, and until when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct LiveInvitation {
    pub method: InvitationMethod,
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
    /// The passkey is the account's last way to sign in (no other passkey, and not the
    /// password with the authenticator app).
    LastPasskey,
    /// This Hub has no passkeys: it runs without PostgreSQL, or its origin is an IP address,
    /// which browsers refuse as the WebAuthn relying party id.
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
            PasskeyError::LastPasskey => 409,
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
            PasskeyError::LastPasskey => "passkey_last",
            PasskeyError::Unavailable => "passkeys_unavailable",
            PasskeyError::Database(_) => "internal",
        }
    }

    pub fn message(&self) -> String {
        match self {
            PasskeyError::Invalid(m) => m.clone(),
            PasskeyError::NotFound => "No such passkey".into(),
            PasskeyError::InvitationInvalid => "The invitation is unknown, used, expired, issued for another account, or for the other method".into(),
            PasskeyError::Exists => "A passkey with this credential or name exists for the account".into(),
            PasskeyError::NoPasskey => "This account has no passkey; enter an authenticator code instead".into(),
            PasskeyError::LastPasskey => "This is the last way to sign in: register another passkey, or turn the authenticator app on with the password, before removing it".into(),
            PasskeyError::Unavailable => "Passkeys are off on this Hub: it runs without PostgreSQL, or its origin is an IP address, which browsers refuse for passkeys".into(),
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

/// Issue an invitation for the account, of the method the issuer chose: 256 random bits as the
/// token (base64url, 43 characters, returned once), its SHA-256 in the table.
pub async fn issue_invitation(pool: &PgPool, account_id: i64, created_by: &str, now_ms: u64, method: InvitationMethod) -> Result<Invitation, PasskeyError> {
    let token = crate::sessions::new_cookie_value();
    let hash = crate::sessions::token_hash(&token);
    let expires_at_ms = now_ms + INVITATION_LIFETIME_MS;
    sqlx::query("INSERT INTO account_invitations (account_id, token_hash, created_by, expires_at, method) VALUES ($1, $2, $3, to_timestamp($4::double precision / 1000.0), $5)")
        .bind(account_id)
        .bind(hash.as_slice())
        .bind(created_by)
        .bind(expires_at_ms as i64)
        .bind(method.as_str())
        .execute(pool)
        .await?;
    Ok(Invitation { token, expires_at_ms, method })
}

/// Consume an invitation of `method`: the one live row of that method of the account with this
/// token hash gets `used_at`. `InvitationInvalid` when nothing matched (unknown, used,
/// expired, another account's, or an invitation of the other method). Runs on a pool or inside the
/// transaction that stores what the invitation buys, so a refused use changes nothing.
pub async fn consume_invitation<'e, E>(executor: E, account_id: i64, token: &str, now_ms: u64, method: InvitationMethod) -> Result<(), PasskeyError>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    if !crate::sessions::looks_like_cookie_value(token) {
        return Err(PasskeyError::InvitationInvalid);
    }
    let hash = crate::sessions::token_hash(token);
    let updated = sqlx::query(
        "UPDATE account_invitations SET used_at = to_timestamp($3::double precision / 1000.0) \
         WHERE token_hash = $1 AND account_id = $2 AND used_at IS NULL AND expires_at > to_timestamp($3::double precision / 1000.0) AND method = $4",
    )
    .bind(hash.as_slice())
    .bind(account_id)
    .bind(now_ms as i64)
    .bind(method.as_str())
    .execute(executor)
    .await?
    .rows_affected();
    if updated == 1 {
        Ok(())
    } else {
        Err(PasskeyError::InvitationInvalid)
    }
}

/// The live invitation of the account with this token: its method and its expiry, `None` when
/// there is none (unknown, used, expired or another account's). The register options step and the
/// page that opens the link read it; the finish consumes it.
pub async fn live_invitation(pool: &PgPool, account_id: i64, token: &str, now_ms: u64) -> Result<Option<LiveInvitation>, PasskeyError> {
    if !crate::sessions::looks_like_cookie_value(token) {
        return Ok(None);
    }
    let hash = crate::sessions::token_hash(token);
    let live: Option<(String, i64)> = sqlx::query_as("SELECT method, (extract(epoch FROM expires_at) * 1000.0)::bigint FROM account_invitations WHERE token_hash = $1 AND account_id = $2 AND used_at IS NULL AND expires_at > to_timestamp($3::double precision / 1000.0)")
        .bind(hash.as_slice())
        .bind(account_id)
        .bind(now_ms as i64)
        .fetch_optional(pool)
        .await?;
    Ok(live.and_then(|(method, expires_at_ms)| {
        // The table's own CHECK narrows the column to these two words.
        let method = match method.as_str() {
            "password" => InvitationMethod::Password,
            "passkey" => InvitationMethod::Passkey,
            _ => return None,
        };
        Some(LiveInvitation { method, expires_at_ms: expires_at_ms.max(0) as u64 })
    }))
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
