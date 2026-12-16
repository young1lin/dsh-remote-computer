//! Hub accounts: Argon2id password hashes, the login state machine (lockout,
//! per-IP rate limit, bounded Argon2id concurrency) and the administrator functions behind
//! `dsh-remote-hub account ...`. Table: `accounts` (`migrations/0001_init.sql`); the cookie
//! sessions are in [`crate::sessions`].
//!
//! An account is created by `account add` without a password and bootstrapped through a
//! one-time invitation ([`crate::passkeys`]): a passkey invitation has the browser register a
//! passkey ([`crate::webauthn`]); a password invitation has the person set the account's
//! password at the link, which is the way in on a Hub reached at an IP address, where no browser
//! makes a passkey (2026-12-06). The web signs in with that passkey or with the account and a
//! password (`account password` sets one from the Hub command line). A session is the web's
//! cookie only: the token login of a plugin or a command line, and the device it bound, left on
//! 2026-12-05 (owner decision, `docs/implement/hub-admin-2026-12-05.md`).
//!
//! Administrators (the same decision): an account with `is_admin` manages the Hub's accounts
//! from the web app - creates one, deletes one, overwrites its password, resets its second
//! factor, makes it an administrator or not. The first account is one: [`Accounts::add`] makes
//! the new account an administrator while none exists. The Hub keeps at least one: the last
//! administrator can be neither deleted nor unmade ([`AccountError::LastAdmin`]). Deleting an
//! account removes the machines only it could reach ([`Accounts::machines_only_of`]).
//!
//! Rules:
//! - The password is seen only inside the login request; the Hub stores its Argon2id PHC string
//!   and nothing else about it. The cost is the pairing code stretch cost of
//!   `drc-client-core` (64 MiB, 3 passes, 1 lane), reused by the owner's instruction.
//! - An unknown account and a wrong password answer the same `bad_credentials` after the same
//!   Argon2id work (a fixed dummy hash), so neither the wording nor the timing tells a name.
//! - Five failures lock the account 15 minutes, the next five 1 hour, then 1 day. A locked
//!   account is refused before any password work and such attempts do not count; a successful
//!   login resets the counters.
//! - Argon2id runs on the blocking pool under a semaphore of at most `ARGON2_PERMITS` permits;
//!   a request that finds none is answered `429 busy` instead of queuing.
//! - At most `LOGIN_ATTEMPTS_PER_MINUTE` login attempts a minute per peer IP, in memory (one
//!   Hub instance per database is already the rule for device keys). Behind the TLS proxy every
//!   request shares the proxy's address, so this limit is then per proxy, not per user.
//! - Logs carry the account id and the reason; never a password, a cookie value or a hash.
//! - A sign-in with a passkey mints the same session row as a login, after the crate verified
//!   the assertion against the stored credential and the user handle named the account.
//! - An invitation is valid 15 minutes and once; its token is printed or shown once and stored
//!   hashed, like a cookie value.
//! - A credential change (a password set or overwritten, a second factor reset, the account
//!   disabled) moves the account's `credential_epoch` in the transaction that
//!   ends its sessions; a sign-in mints its session only while the epoch is the one it read
//!   before it verified the credentials ([`Accounts::mint_session`]), so a sign-in with the old password that was in
//!   flight during the change gets no session (2026-12-05, a finding of the independent review).

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use sqlx::postgres::PgPool;
use tokio::sync::Semaphore;

use webauthn_rs::prelude::Uuid;

use crate::hub::{Clock, Hub, CLOSE_SESSION_ENDED};
use crate::passkeys::{self, Invitation, InvitationMethod, PasskeyError, PasskeyRow};
use crate::sessions::{self, Lifetime, NewSession, SessionRow};
use crate::webauthn::{self, PasskeyRowCredential, Registration, RelyingParty, RpError};
use crate::store::StoreError;
use crate::{hub_events, machine_grants, proofs, tunnel, log_info, log_warn};

/// Argon2id cost of a password hash: the parameters of the pairing code stretch
/// (`drc_client_core::crypto::ARGON2_*`), by the owner's instruction of 2026-12-02.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasswordPolicy {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl PasswordPolicy {
    /// 64 MiB, 3 passes, 1 lane (about 0.3 s per verification in a release build).
    pub const PAIRING: PasswordPolicy = PasswordPolicy { m_cost_kib: 65_536, t_cost: 3, p_cost: 1 };
    /// Cheap parameters for tests; never the default of a running Hub.
    pub const TEST: PasswordPolicy = PasswordPolicy { m_cost_kib: 8, t_cost: 1, p_cost: 1 };

    fn argon2(self) -> Argon2<'static> {
        let params = Params::new(self.m_cost_kib, self.t_cost, self.p_cost, Some(32)).expect("valid Argon2id parameters");
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    }
}

/// Minimum password length (owner decision 2026-12-02).
pub const MIN_PASSWORD_CHARS: usize = 12;
/// Largest password the login route and `account add` accept (bytes).
pub const MAX_PASSWORD_BYTES: usize = 1024;
/// Failures that lock an account.
pub const FAILURES_PER_LOCK: i16 = 5;
/// Concurrent Argon2id verifications (at most the core count, capped).
pub const ARGON2_PERMITS: usize = 4;
/// Login attempts one peer IP may make per minute.
pub const LOGIN_ATTEMPTS_PER_MINUTE: usize = 10;
const RATE_WINDOW_MS: u64 = 60_000;
/// Peers the rate-limit table remembers; past it a new peer is admitted without counting.
const RATE_TABLE_CAP: usize = 4096;
/// Answered when the Argon2id permits are exhausted; the client may retry after this.
const BUSY_RETRY_MS: u64 = 1_000;

/// Lock duration of the `level`-th lock: 15 minutes, 1 hour, then 1 day.
pub fn lock_duration_ms(level: u32) -> u64 {
    match level {
        1 => 15 * 60_000,
        2 => 60 * 60_000,
        _ => 24 * 60 * 60_000,
    }
}

/// A new Argon2id PHC string for `password`.
pub fn hash_password(policy: PasswordPolicy, password: &str) -> Result<String, StoreError> {
    let salt = SaltString::generate(&mut rand::rngs::OsRng);
    policy.argon2().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| StoreError::Database(format!("argon2: {e}")))
}

/// Whether `password` matches a stored PHC string (parameters read from the string itself;
/// constant-time comparison; a malformed string verifies nothing).
pub fn verify_password(password: &str, phc: &str) -> bool {
    match PasswordHash::new(phc) {
        Ok(parsed) => Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok(),
        Err(_) => false,
    }
}

/// Whether an account name is acceptable (the same rule as the table's CHECK).
pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Whether a password may be set: at least `MIN_PASSWORD_CHARS` characters, at most
/// `MAX_PASSWORD_BYTES` bytes, no control characters.
pub fn password_problem(password: &str) -> Option<&'static str> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        Some("the password must be at least 12 characters")
    } else if password.len() > MAX_PASSWORD_BYTES {
        Some("the password must be at most 1024 bytes")
    } else if password.chars().any(char::is_control) {
        Some("the password must not contain control characters")
    } else {
        None
    }
}

/// One account row as the Hub reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub id: i64,
    pub name: String,
    /// The Argon2id PHC string; never logged. `None`: a passkey-only account, which the
    /// password login refuses like a wrong password.
    pub password_hash: Option<String>,
    /// The WebAuthn user handle of the account (16 bytes as a UUID): the authenticator stores it
    /// with a discoverable credential and returns it at a username-less sign-in.
    pub webauthn_user_id: Uuid,
    pub failed_logins: i16,
    pub lock_level: i16,
    pub locked_until_ms: Option<i64>,
    pub created_at_ms: i64,
    pub disabled_at_ms: Option<i64>,
    /// Moves with every credential change: a sign-in mints its session only
    /// under the epoch it read.
    pub credential_epoch: i64,
}

/// An account as the administrator sees it (no hash).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AccountSummary {
    pub id: i64,
    pub name: String,
    /// A password is set: the account can sign in with it (and its second factor) on the web.
    #[serde(rename = "hasPassword")]
    pub has_password: bool,
    pub failed_logins: i16,
    pub lock_level: i16,
    /// ms since the epoch, when a lock is in force or was last set.
    #[serde(rename = "lockedUntilMs")]
    pub locked_until_ms: Option<i64>,
    #[serde(rename = "createdAtMs")]
    pub created_at_ms: i64,
    #[serde(rename = "disabledAtMs")]
    pub disabled_at_ms: Option<i64>,
    /// The account manages the Hub's accounts (2026-12-05).
    pub admin: bool,
    /// Two-step sign-in with an authenticator app is on.
    #[serde(rename = "totpEnabled")]
    pub totp_enabled: bool,
    /// The account's registered passkeys.
    pub passkeys: i64,
}

/// A machine only one account can reach: what deleting that account removes with it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OwnMachine {
    #[serde(rename = "machineId")]
    pub machine_id: String,
    /// The allowlist label (the name the join asked for), possibly empty.
    pub label: String,
}

/// What deleting an account removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleted {
    pub account_id: i64,
    /// The machines only the account could reach, gone with it (allowlist row, grants,
    /// tickets); a running Hub attached to this store also closed their tunnels.
    pub machines: Vec<OwnMachine>,
    /// The sessions that ended.
    pub sessions: usize,
}

/// The TOTP state of an account as the signed-in account sees it (never the secret).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct TotpStatus {
    pub enabled: bool,
    /// A secret is set and waits for its first code.
    pub pending: bool,
}

/// A fresh pending secret, answered once by the setup route.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TotpSetup {
    pub secret: String,
    /// The `otpauth://` URI of the QR code.
    pub uri: String,
    pub enabled: bool,
}

/// The lock state after a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LockState {
    failed_logins: i16,
    lock_level: i16,
    locked_until_ms: Option<i64>,
}

/// A successful login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    /// The cookie value, once, for the `Set-Cookie` header; never stored or logged.
    pub cookie: String,
    pub account: String,
    pub account_id: i64,
    pub session: NewSession,
    /// The second factor this sign-in verified: `"totp"` for the code of a password sign-in,
    /// `"passkey"` for a passkey sign-in, `None` for a password alone (an account whose factor is
    /// a passkey, or that has none yet). The router records it as the new session's proof for one
    /// Open ([`crate::proofs::Proofs::record_sign_in`]).
    pub factor: Option<&'static str>,
}

/// The summary of an account with the invitation its creation issued (the token once).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountWithInvitation {
    pub account: AccountSummary,
    pub invitation: Invitation,
}

/// Every refusal of the account routes, with its HTTP mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountError {
    /// Unknown account or wrong password (one answer for both).
    BadCredentials,
    /// The account is locked; retry after this many ms.
    Locked { retry_after_ms: u64 },
    /// The administrator disabled the account (the password was right).
    Disabled,
    /// Too many attempts from this peer IP.
    RateLimited { retry_after_ms: u64 },
    /// Every Argon2id permit is in use.
    Busy { retry_after_ms: u64 },
    /// The Hub runs without PostgreSQL; accounts need it.
    Unavailable,
    /// An invalid name or password (`account add`, the request shape).
    Invalid(String),
    Exists,
    NotFound,
    /// The account turned TOTP on and the login carried no code (nothing is counted).
    TotpRequired,
    /// The code was wrong, malformed, outside the window or a replay (counted like a wrong
    /// password).
    TotpWrong,
    /// An authenticator code was sent to prove with while two-step sign-in is off for the
    /// account (nothing is counted): a passkey proves it.
    TotpOff,
    /// TOTP is on: the secret cannot be replaced before it is disabled.
    TotpEnabled,
    /// The account is the Hub's last administrator: it can be neither deleted nor unmade.
    LastAdmin,
    /// The passkey store refused (an invitation, a name, a credential).
    Passkey(PasskeyError),
    /// The relying party refused the browser's credential.
    Rp(RpError),
    Database(String),
}

impl AccountError {
    pub fn status(&self) -> u16 {
        match self {
            AccountError::TotpRequired | AccountError::TotpWrong => 401,
            AccountError::TotpOff => 400,
            AccountError::TotpEnabled | AccountError::LastAdmin => 409,
            AccountError::Passkey(error) => error.status(),
            AccountError::Rp(error) => match error {
                RpError::Configuration(_) => 503,
                RpError::Verification(_) | RpError::ChallengeUnknown => 401,
            },
            AccountError::BadCredentials => 401,
            AccountError::Locked { .. } => 423,
            AccountError::Disabled => 403,
            AccountError::RateLimited { .. } | AccountError::Busy { .. } => 429,
            AccountError::Unavailable => 503,
            AccountError::Invalid(_) => 400,
            AccountError::Exists => 409,
            AccountError::NotFound => 404,
            AccountError::Database(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            AccountError::TotpRequired => "totp_required",
            AccountError::TotpWrong => "totp_wrong",
            AccountError::TotpOff => "totp_off",
            AccountError::TotpEnabled => "totp_enabled",
            AccountError::LastAdmin => "last_admin",
            AccountError::Passkey(error) => error.code(),
            AccountError::Rp(error) => error.code(),
            AccountError::BadCredentials => "bad_credentials",
            AccountError::Locked { .. } => "locked",
            AccountError::Disabled => "account_disabled",
            AccountError::RateLimited { .. } => "rate_limited",
            AccountError::Busy { .. } => "busy",
            AccountError::Unavailable => "accounts_unavailable",
            AccountError::Invalid(_) => "invalid_request",
            AccountError::Exists => "account_exists",
            AccountError::NotFound => "account_not_found",
            AccountError::Database(_) => "internal",
        }
    }

    pub fn retry_after_ms(&self) -> Option<u64> {
        match self {
            AccountError::Locked { retry_after_ms } | AccountError::RateLimited { retry_after_ms } | AccountError::Busy { retry_after_ms } => Some(*retry_after_ms),
            _ => None,
        }
    }

    pub fn message(&self) -> String {
        match self {
            AccountError::TotpRequired => "Enter the code of your authenticator app".into(),
            AccountError::TotpWrong => "The authenticator code is wrong or was already used".into(),
            AccountError::TotpOff => "Two-step sign-in with an authenticator app is off for this account; prove with a passkey instead".into(),
            AccountError::TotpEnabled => "Two-step sign-in is on; disable it before setting a new secret".into(),
            AccountError::LastAdmin => "This is the Hub's last administrator: make another account one first".into(),
            AccountError::Passkey(error) => error.message(),
            AccountError::Rp(error) => error.message(),
            AccountError::BadCredentials => "Account or password wrong".into(),
            AccountError::Locked { retry_after_ms } => format!("Locked; try again in {} minutes", retry_after_ms.div_ceil(60_000)),
            AccountError::Disabled => "This account is disabled".into(),
            AccountError::RateLimited { .. } => "Too many login attempts; try again in a minute".into(),
            AccountError::Busy { .. } => "The Hub is verifying other logins; try again shortly".into(),
            AccountError::Unavailable => "Accounts need PostgreSQL (DRC_PG_URL); this Hub runs in memory".into(),
            AccountError::Invalid(m) => m.clone(),
            AccountError::Exists => "An account with this name exists".into(),
            AccountError::NotFound => "No such account".into(),
            AccountError::Database(_) => "Database error".into(),
        }
    }
}

impl From<PasskeyError> for AccountError {
    fn from(error: PasskeyError) -> Self {
        AccountError::Passkey(error)
    }
}

impl From<StoreError> for AccountError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Connect(m) | StoreError::Database(m) => AccountError::Database(m),
        }
    }
}

/// Per-IP login rate limit: a sliding one-minute window per peer, at most
/// `LOGIN_ATTEMPTS_PER_MINUTE` entries. Admits without counting once the table holds
/// `RATE_TABLE_CAP` peers and none of their windows expired (the lockout and the Argon2id
/// permits still bound the cost of a flood from many addresses).
#[derive(Default)]
pub struct LoginLimiter {
    peers: Mutex<HashMap<IpAddr, VecDeque<u64>>>,
}

impl LoginLimiter {
    fn lock(&self) -> MutexGuard<'_, HashMap<IpAddr, VecDeque<u64>>> {
        self.peers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Record an attempt at `now_ms`; `Err(retry_after_ms)` when the peer spent its window.
    pub fn check(&self, ip: IpAddr, now_ms: u64) -> Result<(), u64> {
        let mut peers = self.lock();
        let expired = |t: &u64| now_ms.saturating_sub(*t) >= RATE_WINDOW_MS;
        if let Some(window) = peers.get_mut(&ip) {
            while window.front().is_some_and(expired) {
                window.pop_front();
            }
            if window.len() >= LOGIN_ATTEMPTS_PER_MINUTE {
                let oldest = window.front().copied().unwrap_or(now_ms);
                return Err(RATE_WINDOW_MS - now_ms.saturating_sub(oldest));
            }
            window.push_back(now_ms);
            return Ok(());
        }
        if peers.len() >= RATE_TABLE_CAP {
            peers.retain(|_, window| {
                while window.front().is_some_and(expired) {
                    window.pop_front();
                }
                !window.is_empty()
            });
            if peers.len() >= RATE_TABLE_CAP {
                return Ok(());
            }
        }
        peers.insert(ip, VecDeque::from([now_ms]));
        Ok(())
    }
}

/// The account store of a PostgreSQL-backed Hub.
pub struct Accounts {
    pool: PgPool,
    policy: PasswordPolicy,
    now: Clock,
    argon2: Arc<Semaphore>,
    limiter: LoginLimiter,
    /// The hash an unknown account is verified against (lazily minted with the real cost on
    /// the blocking pool, never on a runtime thread).
    dummy: Arc<OnceLock<String>>,
    /// The WebAuthn relying party of the Hub's public origin; `None` when the origin cannot
    /// be one (an IP literal) or the caller did not attach it - the passkey routes answer 503.
    passkeys: Option<RelyingParty>,
    /// The key that seals the authenticator secrets of the accounts (2026-12-06, [`crate::sealed`]):
    /// `None` until the Hub binary attaches it, and then no secret can be sealed or opened -
    /// the TOTP routes refuse instead of keeping a secret in clear.
    secrets: Option<crate::sealed::Sealer>,
    /// The fresh proofs of signed-in sessions (the owner's rules of 2026-12-03 20:05, 20:37 and
    /// 20:45): in memory, by session hash; see [`proofs`].
    proofs: proofs::Proofs,
    /// The running Hub, when this store serves one, so a session it ends (logout, a disabled or
    /// deleted account, a revoked session, a password change) also closes the machine page
    /// streams opened with it and ends its machine cookies. Unset in the binary's subcommands,
    /// which run in their own process: there the row ends and the session is refused from its next
    /// request, while a stream that is already open stays until it closes.
    hub: OnceLock<Arc<Hub>>,
}

impl Accounts {
    pub fn new(pool: PgPool, policy: PasswordPolicy, now: Clock) -> Self {
        Accounts { pool, policy, now, argon2: Arc::new(Semaphore::new(ARGON2_PERMITS)), limiter: LoginLimiter::default(), dummy: Arc::new(OnceLock::new()), passkeys: None, secrets: None, proofs: proofs::Proofs::default(), hub: OnceLock::new() }
    }

    /// Attach the key the Hub seals authenticator secrets under ([¤crate::sealed::Sealer¤]). The Hub
    /// binary sets it before it serves and in each subcommand; a test that touches a secret
    /// sets a test key.
    pub fn with_secrets(mut self, sealer: crate::sealed::Sealer) -> Self {
        self.secrets = Some(sealer);
        self
    }

    /// The sealing key, or the refusal of a store that has none: never a secret in clear.
    fn secrets(&self) -> Result<&crate::sealed::Sealer, AccountError> {
        self.secrets.as_ref().ok_or_else(|| AccountError::Database(format!("no secrets key ({}): an authenticator secret cannot be sealed or opened", crate::sealed::KEY_FILE_VARIABLE)))
    }

    /// The Hub whose sockets of a session this store ends are closed (1008
    /// "session ended") at once. Set once by the Hub binary before it serves; a test rig sets it
    /// to observe the close.
    pub fn end_sessions_through(&self, hub: Arc<Hub>) {
        let _ = self.hub.set(hub);
    }

    /// Close the machine page streams opened with the session `hash` and end its machine cookies,
    /// when a Hub is attached.
    fn kick_session(&self, hash: &[u8; 32]) {
        if let Some(hub) = self.hub.get() {
            let closed = hub.kick_session(hash, CLOSE_SESSION_ENDED);
            log_info!("session streams closed token_hash_prefix={} streams={closed}", sessions::hex(&hash[..8]));
        }
    }

    /// Close the streams and machine cookies of every session in `hashes` (after the commit that
    /// ended them).
    fn kick_sessions(&self, hashes: &[[u8; 32]]) {
        hashes.iter().for_each(|hash| self.kick_session(hash));
    }

    /// Whether this store serves no running Hub (the binary's subcommands): what it ends is then
    /// told to a running Hub through [`hub_events`], in the same transaction.
    fn detached(&self) -> bool {
        self.hub.get().is_none()
    }

    /// End the live sessions of the account (all of them, or all but `keep`) inside `tx`, and,
    /// for a detached store, tell a running Hub on commit. The hashes ended, for
    /// [`Self::kick_sessions`] after the commit.
    async fn end_sessions_in(&self, tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, account_id: i64, keep: Option<&[u8; 32]>) -> Result<Vec<[u8; 32]>, AccountError> {
        let ended: Vec<Vec<u8>> = sqlx::query_scalar("UPDATE account_sessions SET revoked_at = now() WHERE account_id = $1 AND revoked_at IS NULL AND ($2::bytea IS NULL OR token_hash <> $2) RETURNING token_hash")
            .bind(account_id)
            .bind(keep.map(|hash| hash.as_slice()))
            .fetch_all(&mut **tx)
            .await
            .map_err(|e| AccountError::Database(e.to_string()))?;
        let ended: Vec<[u8; 32]> = ended.into_iter().filter_map(|hash| <[u8; 32]>::try_from(hash.as_slice()).ok()).collect();
        if self.detached() {
            hub_events::sessions_ended(tx, &ended).await?;
        }
        Ok(ended)
    }

    /// Attach the relying party for the Hub's public origin (`None` keeps the passkey routes
    /// answering 503; the caller logs why).
    pub fn with_passkeys(mut self, relying_party: Option<RelyingParty>) -> Self {
        self.passkeys = relying_party;
        self
    }

    pub fn passkeys(&self) -> Option<&RelyingParty> {
        self.passkeys.as_ref()
    }

    /// The fresh proofs of signed-in sessions, by session hash (what opening or removing a
    /// machine, a factor change, a password change and an administrator action ask for).
    pub fn proofs(&self) -> &proofs::Proofs {
        &self.proofs
    }

    pub fn policy(&self) -> PasswordPolicy {
        self.policy
    }

    fn rp(&self) -> Result<&RelyingParty, AccountError> {
        self.passkeys.as_ref().ok_or(AccountError::Passkey(PasskeyError::Unavailable))
    }

    /// The pool of the account tables (the allowlist and the machine tables live in the same
    /// database).
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// The store's clock (the tests inject one); the audit records of the command line use it.
    pub fn now_ms(&self) -> u64 {
        (self.now)()
    }

    /// Verify a login and mint its session. The lockout is checked before any password work;
    /// the password is verified on the blocking pool under a permit; then, when the account
    /// turned TOTP on, the code is verified (a missing one counts nothing, a wrong or replayed
    /// one counts like a wrong password).
    pub async fn login(&self, ip: IpAddr, name: &str, password: &str, totp: Option<&str>, keep: bool, client: Option<&str>) -> Result<Login, AccountError> {
        let now = self.now_ms();
        if let Err(retry_after_ms) = self.limiter.check(ip, now) {
            log_info!("login refused reason=rate_limited peer={ip}");
            return Err(AccountError::RateLimited { retry_after_ms });
        }
        let row = self.by_name(name).await?;
        if let Some(until) = row.as_ref().and_then(|r| r.locked_until_ms).filter(|until| *until as u64 > now) {
            log_info!("login refused reason=locked account_id={}", row.as_ref().map(|r| r.id).unwrap_or(0));
            return Err(AccountError::Locked { retry_after_ms: until as u64 - now });
        }
        if password.len() > MAX_PASSWORD_BYTES {
            return Err(AccountError::BadCredentials);
        }
        let permit = self.argon2.clone().try_acquire_owned().map_err(|_| {
            log_warn!("login refused reason=busy permits={ARGON2_PERMITS}");
            AccountError::Busy { retry_after_ms: BUSY_RETRY_MS }
        })?;
        let expected = row.as_ref().and_then(|r| r.password_hash.clone());
        let password = password.to_owned();
        let policy = self.policy;
        let dummy = self.dummy.clone();
        let ok = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let expected = expected.unwrap_or_else(|| dummy.get_or_init(|| hash_password(policy, &sessions::new_cookie_value()).unwrap_or_default()).clone());
            verify_password(&password, &expected)
        })
        .await
        .unwrap_or(false);
        let Some(row) = row else {
            log_info!("login refused reason=bad_credentials known=false");
            return Err(AccountError::BadCredentials);
        };
        if !ok {
            return self.refused_after_failure(row.id, now, "bad_credentials", AccountError::BadCredentials).await;
        }
        if row.disabled_at_ms.is_some() {
            log_info!("login refused reason=account_disabled account_id={}", row.id);
            return Err(AccountError::Disabled);
        }
        // The second factor. Only an enabled secret asks for a code: a pending one (set, not
        // yet verified) changes nothing at login.
        let (stored, totp_on, last_step) = self.totp_row(row.id).await?;
        if totp_on {
            let Some(code) = totp else {
                log_info!("login refused reason=totp_required account_id={}", row.id);
                return Err(AccountError::TotpRequired);
            };
            let Some(stored) = stored else { return Err(AccountError::Database("totp_enabled without a secret".to_owned())) };
            // Opened for this check alone: a key that does not open it refuses the code.
            let secret = self.open_totp(row.id, &stored)?;
            // The accepted step is stored under a condition that makes a replay lose, two
            // requests racing with one code included.
            let accepted = match crate::totp::verify(&secret, code, now, last_step) {
                Err(crate::totp::TotpError::InvalidSecret) => return Err(AccountError::Database("totp_secret is not base32".to_owned())),
                Err(crate::totp::TotpError::WrongCode) => false,
                Ok(step) => sqlx::query("UPDATE accounts SET totp_last_step = $2 WHERE id = $1 AND (totp_last_step IS NULL OR totp_last_step < $2)")
                    .bind(row.id)
                    .bind(step)
                    .execute(&self.pool)
                    .await
                    .map_err(|e| AccountError::Database(e.to_string()))?
                    .rows_affected()
                    > 0,
            };
            if !accepted {
                return self.refused_after_failure(row.id, now, "totp_wrong", AccountError::TotpWrong).await;
            }
        }
        sqlx::query("UPDATE accounts SET failed_logins = 0, lock_level = 0, locked_until = NULL WHERE id = $1")
            .bind(row.id)
            .execute(&self.pool)
            .await
            .map_err(|e| AccountError::Database(e.to_string()))?;
        log_info!("login ok account_id={} keep={} expires_in_ms={}", row.id, keep, Lifetime::from_keep(keep).max_age_secs() * 1000);
        let mut login = self.mint_session(&row, keep, client, ip).await?;
        // Reached with TOTP on only past an accepted code (a missing or refused one returned).
        if totp_on {
            login.factor = Some("totp");
        }
        Ok(login)
    }

    /// Count a failure (a wrong password, a wrong or replayed code) and answer as the login
    /// does: `locked` when this failure locked the account, else `error`.
    async fn refused_after_failure(&self, account_id: i64, now: u64, reason: &str, error: AccountError) -> Result<Login, AccountError> {
        Err(self.count_failure(account_id, now, reason, error).await?)
    }

    /// [`Self::refused_after_failure`] for a request that mints nothing (the fresh proof):
    /// the error to answer, `locked` when this failure locked the account, else `error`.
    async fn count_failure(&self, account_id: i64, now: u64, reason: &str, error: AccountError) -> Result<AccountError, AccountError> {
        match self.record_failure(account_id).await? {
            state if state.locked_until_ms.is_some_and(|until| until as u64 > now) => {
                log_info!("login locked account_id={account_id} level={} minutes={} reason={reason}", state.lock_level, lock_duration_ms(state.lock_level as u32) / 60_000);
                Ok(AccountError::Locked { retry_after_ms: state.locked_until_ms.unwrap_or(0) as u64 - now })
            }
            state => {
                log_info!("login refused reason={reason} account_id={account_id} failures={}", state.failed_logins);
                Ok(error)
            }
        }
    }

    /// The TOTP columns of an account: what the column holds for the secret (the sealed form
    /// of [`crate::sealed`]; `None` when none is set), whether it is on, and the last step the
    /// Hub accepted. Nothing is opened here: a caller that checks a code calls
    /// [`Self::open_totp`], so the state of a factor stays readable under a key that opens
    /// nothing - which is when an administrator needs to see it, to reset it.
    async fn totp_row(&self, account_id: i64) -> Result<(Option<String>, bool, Option<i64>), AccountError> {
        Ok(sqlx::query_as::<_, (Option<String>, bool, Option<i64>)>("SELECT totp_secret, totp_enabled, totp_last_step FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| AccountError::Database(e.to_string()))?
            .ok_or(AccountError::NotFound)?)
    }

    /// Open the sealed secret of an account; it lives on the stack of the call. A key that does
    /// not open it is a database error: the check that needed the secret is refused, and nothing
    /// falls back to clear.
    fn open_totp(&self, account_id: i64, stored: &str) -> Result<String, AccountError> {
        self.secrets()?.open(account_id, stored).map_err(|error| AccountError::Database(format!("totp_secret {error}")))
    }

    /// Whether TOTP is on for the account, and whether a secret waits for its first code.
    pub async fn totp_status(&self, account_id: i64) -> Result<TotpStatus, AccountError> {
        let (stored, enabled, _) = self.totp_row(account_id).await?;
        Ok(TotpStatus { enabled, pending: !enabled && stored.is_some() })
    }

    /// Set a fresh pending secret for the account (replacing a pending one) and return it with
    /// its `otpauth://` URI, once: the web client shows the QR code and forgets the secret.
    /// An enabled secret is 409 `totp_enabled` (disable first).
    pub async fn totp_setup(&self, account_id: i64) -> Result<TotpSetup, AccountError> {
        let secret = crate::totp::generate_secret();
        // The column keeps the sealed secret only; the clear one goes to the account, once.
        let sealed = self.secrets()?.seal(account_id, &secret);
        let changed = sqlx::query("UPDATE accounts SET totp_secret = $2, totp_enabled = FALSE, totp_last_step = NULL WHERE id = $1 AND totp_enabled = FALSE")
            .bind(account_id)
            .bind(&sealed)
            .execute(&self.pool)
            .await
            .map_err(|e| AccountError::Database(e.to_string()))?
            .rows_affected();
        if changed == 0 {
            return Err(AccountError::TotpEnabled);
        }
        let name = self.summary(account_id).await?.ok_or(AccountError::NotFound)?.name;
        log_info!("totp secret set account_id={account_id}");
        Ok(TotpSetup { uri: crate::totp::uri(&name, &secret), secret, enabled: false })
    }

    /// Verify `code` against the pending secret and turn TOTP on; the step is stored, so the
    /// code that turned it on is not accepted again.
    pub async fn totp_verify(&self, account_id: i64, code: &str) -> Result<TotpStatus, AccountError> {
        let (stored, enabled, last_step) = self.totp_row(account_id).await?;
        if enabled {
            return Err(AccountError::TotpEnabled);
        }
        let Some(stored) = stored else { return Err(AccountError::Invalid("No secret is waiting: set one up first".into())) };
        let secret = self.open_totp(account_id, &stored)?;
        let step = match crate::totp::verify(&secret, code, self.now_ms(), last_step) {
            Err(crate::totp::TotpError::InvalidSecret) => return Err(AccountError::Database("totp_secret is not base32".to_owned())),
            Err(crate::totp::TotpError::WrongCode) => return Err(AccountError::TotpWrong),
            Ok(step) => step,
        };
        let changed = sqlx::query("UPDATE accounts SET totp_enabled = TRUE, totp_last_step = $2 WHERE id = $1 AND totp_enabled = FALSE")
            .bind(account_id)
            .bind(step)
            .execute(&self.pool)
            .await
            .map_err(|e| AccountError::Database(e.to_string()))?
            .rows_affected();
        if changed == 0 {
            return Err(AccountError::TotpEnabled);
        }
        log_info!("totp enabled account_id={account_id}");
        Ok(TotpStatus { enabled: true, pending: false })
    }

    /// A fresh code of the enabled secret, proving the signed-in session (the owner's design
    /// review of 2026-12-03 20:05, widened at 20:35: opening or removing a machine needs a proof; `POST /api/v0/prove` with `{ code }`). The rate limit, the lockout, the replay
    /// protection and the lock ladder are the login's: a wrong or replayed code counts like a
    /// wrong password and answers 401 `totp_wrong`. With the factor off it answers 400 `totp_off`,
    /// nothing counted: a passkey proves that account ([`Self::prove_with_passkey`]).
    pub async fn totp_prove(&self, ip: IpAddr, account_id: i64, code: &str) -> Result<(), AccountError> {
        let now = self.now_ms();
        if let Err(retry_after_ms) = self.limiter.check(ip, now) {
            log_info!("totp prove refused reason=rate_limited peer={ip}");
            return Err(AccountError::RateLimited { retry_after_ms });
        }
        let row = self.by_name_id(account_id).await?.ok_or(AccountError::NotFound)?;
        if let Some(until) = row.locked_until_ms.filter(|until| *until as u64 > now) {
            log_info!("totp prove refused reason=locked account_id={account_id}");
            return Err(AccountError::Locked { retry_after_ms: until as u64 - now });
        }
        let (stored, enabled, last_step) = self.totp_row(account_id).await?;
        if !enabled {
            return Err(AccountError::TotpOff);
        }
        let Some(stored) = stored else { return Err(AccountError::Database("totp_enabled without a secret".to_owned())) };
        let secret = self.open_totp(account_id, &stored)?;
        // The accepted step is stored under a condition that makes a replay lose, two requests
        // racing with one code included (the login's rule).
        let accepted = match crate::totp::verify(&secret, code, now, last_step) {
            Err(crate::totp::TotpError::InvalidSecret) => return Err(AccountError::Database("totp_secret is not base32".to_owned())),
            Err(crate::totp::TotpError::WrongCode) => false,
            Ok(step) => sqlx::query("UPDATE accounts SET totp_last_step = $2 WHERE id = $1 AND (totp_last_step IS NULL OR totp_last_step < $2)")
                .bind(account_id)
                .bind(step)
                .execute(&self.pool)
                .await
                .map_err(|e| AccountError::Database(e.to_string()))?
                .rows_affected()
                > 0,
        };
        if !accepted {
            return Err(self.count_failure(row.id, now, "totp_wrong", AccountError::TotpWrong).await?);
        }
        log_info!("totp proved account_id={account_id}");
        Ok(())
    }

    /// Turn TOTP off and forget the secret and the last step.
    pub async fn totp_disable(&self, account_id: i64) -> Result<TotpStatus, AccountError> {
        sqlx::query("UPDATE accounts SET totp_enabled = FALSE, totp_secret = NULL, totp_last_step = NULL WHERE id = $1")
            .bind(account_id)
            .execute(&self.pool)
            .await
            .map_err(|e| AccountError::Database(e.to_string()))?;
        log_info!("totp disabled account_id={account_id}");
        Ok(TotpStatus { enabled: false, pending: false })
    }

    /// The Hub command line's `account totp <name>`: the state of the factor and nothing
    /// else. The secret is its account's alone (the owner's decision of 2026-12-06): the
    /// command line shows it to nobody and creates none; the account sets it up on the
    /// Sign-in security page.
    pub async fn totp_status_of(&self, name: &str) -> Result<TotpStatus, AccountError> {
        let row = self.by_name(name).await?.ok_or(AccountError::NotFound)?;
        self.totp_status(row.id).await
    }

    /// The Hub command line's `account totp <name> --clear`: reset the factor.
    pub async fn totp_disable_for(&self, name: &str) -> Result<TotpStatus, AccountError> {
        let row = self.by_name(name).await?.ok_or(AccountError::NotFound)?;
        self.totp_disable(row.id).await
    }

    /// Mint and store the session of a signed-in account (the login's tail; the passkey sign-in
    /// shares it). The cookie value is returned once for the header.
    ///
    /// `row` is the account as the sign-in read it before it verified the credentials. The
    /// session is written only while the account's credential epoch is still that row's and the
    /// account is not disabled, read `FOR SHARE` in the session's transaction: a credential
    /// change (which updates the row and ends the sessions in one transaction) either waits for
    /// this session and then ends it, or went first and this sign-in is refused like a wrong
    /// password (`bad_credentials`).
    async fn mint_session(&self, row: &AccountRow, keep: bool, client: Option<&str>, ip: IpAddr) -> Result<Login, AccountError> {
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let lifetime = Lifetime::from_keep(keep);
        let cookie = sessions::new_cookie_value();
        let session = NewSession { token_hash: sessions::token_hash(&cookie), account_id: row.id, expires_at_ms: self.now_ms() + lifetime.max_age_secs() * 1000, lifetime };
        let mut tx = self.pool.begin().await.map_err(db)?;
        let current: Option<(i64, bool)> = sqlx::query_as("SELECT credential_epoch, disabled_at IS NOT NULL FROM accounts WHERE id = $1 FOR SHARE").bind(row.id).fetch_optional(&mut *tx).await.map_err(db)?;
        match current {
            Some((epoch, false)) if epoch == row.credential_epoch => {}
            Some((_, true)) => {
                log_info!("sign-in refused reason=account_disabled account_id={}", row.id);
                return Err(AccountError::Disabled);
            }
            _ => {
                log_info!("sign-in refused reason=credentials_changed account_id={}", row.id);
                return Err(AccountError::BadCredentials);
            }
        }
        sessions::insert(&mut tx, &session, client, ip).await?;
        tx.commit().await.map_err(db)?;
        Ok(Login { cookie, account: row.name.clone(), account_id: row.id, session, factor: None })
    }

    async fn by_name(&self, name: &str) -> Result<Option<AccountRow>, AccountError> {
        let row: Option<(i64, String, Option<String>, String, i16, i16, Option<i64>, i64, Option<i64>, i64)> = sqlx::query_as(
            "SELECT id, name, password_hash, webauthn_user_id::text, failed_logins, lock_level, \
                    floor(extract(epoch FROM locked_until) * 1000)::bigint, \
                    floor(extract(epoch FROM created_at) * 1000)::bigint, \
                    floor(extract(epoch FROM disabled_at) * 1000)::bigint, credential_epoch \
             FROM accounts WHERE name = $1",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AccountError::Database(e.to_string()))?;
        row.map(|(id, name, password_hash, webauthn_user_id, failed_logins, lock_level, locked_until_ms, created_at_ms, disabled_at_ms, credential_epoch)| {
            Ok(AccountRow {
                id,
                name,
                password_hash,
                webauthn_user_id: Uuid::parse_str(&webauthn_user_id).map_err(|e| AccountError::Database(format!("webauthn_user_id: {e}")))?,
                failed_logins,
                lock_level,
                locked_until_ms,
                created_at_ms,
                disabled_at_ms,
                credential_epoch,
            })
        })
        .transpose()
    }

    /// The account of an invitation's request (a passkey registration, a password set at the
    /// link): by name, existing, not disabled.
    async fn invited_account(&self, name: &str) -> Result<AccountRow, AccountError> {
        let row = self.by_name(name).await?.ok_or(AccountError::NotFound)?;
        if row.disabled_at_ms.is_some() {
            return Err(AccountError::Disabled);
        }
        Ok(row)
    }

    /// Count a failure under the row lock: the fifth locks at the next level for its duration.
    async fn record_failure(&self, account_id: i64) -> Result<LockState, AccountError> {
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let now = self.now_ms();
        let mut tx = self.pool.begin().await.map_err(db)?;
        let (failed, level): (i16, i16) = sqlx::query_as("SELECT failed_logins, lock_level FROM accounts WHERE id = $1 FOR UPDATE")
            .bind(account_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let failures = failed.saturating_add(1);
        let state = if failures >= FAILURES_PER_LOCK {
            let level = level.saturating_add(1).min(3);
            let until = now + lock_duration_ms(level as u32);
            sqlx::query("UPDATE accounts SET failed_logins = 0, lock_level = $2, locked_until = to_timestamp($3::double precision / 1000.0) WHERE id = $1")
                .bind(account_id)
                .bind(level)
                .bind(until as i64)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            LockState { failed_logins: 0, lock_level: level, locked_until_ms: Some(until as i64) }
        } else {
            sqlx::query("UPDATE accounts SET failed_logins = $2 WHERE id = $1").bind(account_id).bind(failures).execute(&mut *tx).await.map_err(db)?;
            LockState { failed_logins: failures, lock_level: level, locked_until_ms: None }
        };
        tx.commit().await.map_err(db)?;
        Ok(state)
    }

    /// Resolve a cookie value to its live session.
    pub async fn whoami(&self, cookie: &str) -> Result<sessions::LiveSession, AccountError> {
        if !sessions::looks_like_cookie_value(cookie) {
            return Err(AccountError::BadCredentials);
        }
        self.whoami_hash(&sessions::token_hash(cookie)).await
    }

    /// [`Self::whoami`] for a request from `ip`: the row keeps that address as the latest one
    /// the session was used from (2026-12-16, the account's own list of its sessions).
    pub async fn whoami_from(&self, cookie: &str, ip: IpAddr) -> Result<sessions::LiveSession, AccountError> {
        if !sessions::looks_like_cookie_value(cookie) {
            return Err(AccountError::BadCredentials);
        }
        self.whoami_hash_from(&sessions::token_hash(cookie), ip).await
    }

    /// Resolve the hash of a cookie value to its live session (what the Hub keeps for a
    /// machine cookie's session: the Hub never holds the value itself).
    pub async fn whoami_hash(&self, hash: &[u8; 32]) -> Result<sessions::LiveSession, AccountError> {
        sessions::lookup(&self.pool, hash, self.now_ms(), None).await?.ok_or(AccountError::BadCredentials)
    }

    /// [`Self::whoami_hash`] for a request from `ip`.
    pub async fn whoami_hash_from(&self, hash: &[u8; 32], ip: IpAddr) -> Result<sessions::LiveSession, AccountError> {
        sessions::lookup(&self.pool, hash, self.now_ms(), Some(ip)).await?.ok_or(AccountError::BadCredentials)
    }

    /// Revoke the session of a cookie value: the account whose session it ended, `None` when it was
    /// already gone. The connections admitted with the session close (1008 "session ended") through
    /// the attached Hub.
    pub async fn logout(&self, cookie: &str) -> Result<Option<i64>, AccountError> {
        if !sessions::looks_like_cookie_value(cookie) {
            return Ok(None);
        }
        let hash = sessions::token_hash(cookie);
        let account_id = sessions::lookup(&self.pool, &hash, self.now_ms(), None).await?.map(|live| live.account_id);
        let revoked = sessions::revoke(&self.pool, &hash).await?;
        self.kick_session(&hash);
        if revoked {
            log_info!("logout account_id={}", account_id.unwrap_or(0));
        }
        Ok(account_id.filter(|_| revoked))
    }

    /// Create an account with its first invitation, without a password (`dsh-remote-hub account
    /// add <name>`). The invitation's token is in the result once, for the Hub command line to
    /// print; the web registers a passkey with it. The account is an administrator when the Hub
    /// has none yet (the first account).
    pub async fn add(&self, name: &str) -> Result<AccountWithInvitation, AccountError> {
        self.add_by(name, "hub-command").await
    }

    /// [`Accounts::add`] with the invitation's author named (`account:<id>` for an
    /// administrator on the web), for a passkey invitation.
    pub async fn add_by(&self, name: &str, created_by: &str) -> Result<AccountWithInvitation, AccountError> {
        self.add_with(name, created_by, InvitationMethod::Passkey).await
    }

    /// [`Accounts::add_by`] with the invitation's method chosen by the issuer. Whether this
    /// Hub can use a passkey invitation is the caller's check ([`InvitationMethod::or_default`]).
    pub async fn add_with(&self, name: &str, created_by: &str, method: InvitationMethod) -> Result<AccountWithInvitation, AccountError> {
        if !valid_name(name) {
            return Err(AccountError::Invalid("the account name must be 1-64 characters: letters, digits, '.', '_' or '-', starting with a letter or digit".into()));
        }
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        admin_lock(&mut tx).await?;
        let id: i64 = match sqlx::query_scalar("INSERT INTO accounts (name, password_hash) VALUES ($1, NULL) RETURNING id")
            .bind(name)
            .fetch_one(&mut *tx)
            .await
        {
            Ok(id) => id,
            Err(e) if e.as_database_error().is_some_and(|d| d.is_unique_violation()) => return Err(AccountError::Exists),
            Err(e) => return Err(db(e)),
        };
        let first = sqlx::query("UPDATE accounts SET is_admin = true WHERE id = $1 AND NOT EXISTS (SELECT 1 FROM accounts WHERE is_admin)")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected()
            == 1;
        tx.commit().await.map_err(db)?;
        log_info!("account added account_id={id} admin={first}");
        let account = self.summary(id).await?.ok_or(AccountError::NotFound)?;
        let invitation = passkeys::issue_invitation(&self.pool, id, created_by, self.now_ms(), method).await?;
        log_info!("invitation issued account_id={} method={} lifetime_ms={}", id, method.as_str(), passkeys::INVITATION_LIFETIME_MS);
        Ok(AccountWithInvitation { account, invitation })
    }

    /// A fresh invitation for an existing account (`dsh-remote-hub account invite <name>`).
    /// A disabled account gets none: it could register a passkey it cannot sign in with.
    pub async fn invite(&self, name: &str, created_by: &str) -> Result<AccountWithInvitation, AccountError> {
        self.invite_with(name, created_by, InvitationMethod::Passkey).await
    }

    /// [`Accounts::invite`] with the method chosen by the issuer: a passkey to register, or
    /// a password to set at the link (it replaces the account's password, as an administrator's
    /// overwrite does).
    pub async fn invite_with(&self, name: &str, created_by: &str, method: InvitationMethod) -> Result<AccountWithInvitation, AccountError> {
        let row = self.by_name(name).await?.ok_or(AccountError::NotFound)?;
        if row.disabled_at_ms.is_some() {
            return Err(AccountError::Disabled);
        }
        let invitation = passkeys::issue_invitation(&self.pool, row.id, created_by, self.now_ms(), method).await?;
        log_info!("invitation issued account_id={} method={} lifetime_ms={}", row.id, method.as_str(), passkeys::INVITATION_LIFETIME_MS);
        Ok(AccountWithInvitation { account: self.summary(row.id).await?.ok_or(AccountError::NotFound)?, invitation })
    }

    /// Set or replace the password of the account (`dsh-remote-hub account password <name>`,
    /// the Q3 fallback for the Hub command line): a new Argon2id hash, the lockout reset, the
    /// credential epoch moved. The account's sessions stay.
    pub async fn set_password(&self, name: &str, password: &str) -> Result<AccountSummary, AccountError> {
        if let Some(problem) = password_problem(password) {
            return Err(AccountError::Invalid(problem.into()));
        }
        let Some(row) = self.by_name(name).await? else { return Err(AccountError::NotFound) };
        let hash = self.hash(password).await?;
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        store_password_in(&mut tx, row.id, &hash).await?;
        tx.commit().await.map_err(db)?;
        self.summary(row.id).await?.ok_or(AccountError::NotFound)
    }

    /// The account changes its own password (2026-12-05, `POST /api/v0/account/password`): the
    /// new hash and the lockout reset as [`Accounts::set_password`], and every other live session
    /// of the account ends; the session `keep` (the one that asked) stays. The count of the
    /// sessions ended.
    pub async fn change_own_password(&self, account_id: i64, keep: &[u8; 32], password: &str) -> Result<usize, AccountError> {
        if let Some(problem) = password_problem(password) {
            return Err(AccountError::Invalid(problem.into()));
        }
        let hash = self.hash(password).await?;
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        store_password_in(&mut tx, account_id, &hash).await?;
        let ended = self.end_sessions_in(&mut tx, account_id, Some(keep)).await?;
        tx.commit().await.map_err(db)?;
        self.kick_sessions(&ended);
        log_info!("account password changed by itself account_id={account_id} other_sessions_ended={}", ended.len());
        Ok(ended.len())
    }

    /// Hash `password` (checked by the caller) on the blocking pool, before any transaction.
    async fn hash(&self, password: &str) -> Result<String, AccountError> {
        let policy = self.policy;
        let password = password.to_owned();
        Ok(tokio::task::spawn_blocking(move || hash_password(policy, &password)).await.map_err(|e| AccountError::Database(e.to_string()))??)
    }

    /// The summary of the account `name` (an administrator's route checks the target exists
    /// before it spends a proof).
    pub async fn summary_of(&self, name: &str) -> Result<AccountSummary, AccountError> {
        let row = self.by_name(name).await?.ok_or(AccountError::NotFound)?;
        self.summary(row.id).await?.ok_or(AccountError::NotFound)
    }

    // ---- administrators (2026-12-05) ----

    /// An administrator overwrites the password of another account: the new hash and the
    /// lockout reset as [`Accounts::set_password`], and every live session of the account ends
    /// (its connections close through the attached Hub), so whoever signed in with the old one
    /// is out.
    pub async fn overwrite_password(&self, name: &str, password: &str) -> Result<AccountSummary, AccountError> {
        if let Some(problem) = password_problem(password) {
            return Err(AccountError::Invalid(problem.into()));
        }
        let Some(row) = self.by_name(name).await? else { return Err(AccountError::NotFound) };
        let hash = self.hash(password).await?;
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        store_password_in(&mut tx, row.id, &hash).await?;
        let ended = self.end_sessions_in(&mut tx, row.id, None).await?;
        tx.commit().await.map_err(db)?;
        self.kick_sessions(&ended);
        log_info!("account password overwritten account_id={} sessions_ended={}", row.id, ended.len());
        self.summary(row.id).await?.ok_or(AccountError::NotFound)
    }

    /// An administrator resets the second factor of an account whose person lost it: two-step
    /// sign-in off with its secret forgotten, every passkey deleted, every live session ended.
    /// The account signs in with its password next (or registers a passkey through a new
    /// invitation) and sets up a factor again before any locked route answers it.
    pub async fn reset_second_factor(&self, name: &str) -> Result<AccountSummary, AccountError> {
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let row = self.by_name(name).await?.ok_or(AccountError::NotFound)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query("UPDATE accounts SET totp_enabled = FALSE, totp_secret = NULL, totp_last_step = NULL, credential_epoch = credential_epoch + 1 WHERE id = $1").bind(row.id).execute(&mut *tx).await.map_err(db)?;
        let passkeys = sqlx::query("DELETE FROM passkeys WHERE account_id = $1").bind(row.id).execute(&mut *tx).await.map_err(db)?.rows_affected();
        let ended = self.end_sessions_in(&mut tx, row.id, None).await?;
        tx.commit().await.map_err(db)?;
        self.kick_sessions(&ended);
        log_info!("account second factor reset account_id={} passkeys_deleted={passkeys} sessions_ended={}", row.id, ended.len());
        self.summary(row.id).await?.ok_or(AccountError::NotFound)
    }

    /// Make an account an administrator or not (`dsh-remote-hub account admin <name> [--off]`,
    /// and an administrator on the web). The Hub's last administrator cannot be unmade.
    pub async fn set_admin(&self, name: &str, admin: bool) -> Result<AccountSummary, AccountError> {
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        admin_lock(&mut tx).await?;
        let row: Option<(i64, bool)> = sqlx::query_as("SELECT id, is_admin FROM accounts WHERE name = $1 FOR UPDATE").bind(name).fetch_optional(&mut *tx).await.map_err(db)?;
        let Some((id, was)) = row else { return Err(AccountError::NotFound) };
        if was && !admin && other_admins(&mut tx, id).await? == 0 {
            return Err(AccountError::LastAdmin);
        }
        sqlx::query("UPDATE accounts SET is_admin = $2 WHERE id = $1").bind(id).bind(admin).execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        if was != admin {
            log_info!("account admin={admin} account_id={id}");
        }
        self.summary(id).await?.ok_or(AccountError::NotFound)
    }

    /// The machines only the account can reach, by machine id: one it holds an access to
    /// (expired included) or registered (its join ticket named the machine, or its name added
    /// the machine's allowlist row), that no other account holds an access to or is
    /// registering. Deleting the account removes these with it; a machine another account
    /// still reaches stays.
    pub async fn machines_only_of(&self, account_id: i64) -> Result<Vec<OwnMachine>, AccountError> {
        let mut conn = self.pool.acquire().await.map_err(|e| AccountError::Database(e.to_string()))?;
        machines_only_of(&mut *conn, account_id).await
    }

    /// Delete an account (an administrator's action on the web, and `dsh-remote-hub account
    /// delete <name>`). In one transaction: the machines only it can reach go
    /// ([`Accounts::machines_only_of`]: their allowlist rows, their accesses and join tickets),
    /// its sessions go, and the account row goes with everything that cascades from it
    /// (passkeys, invitations, accesses, join tickets, the old device rows). Then, through the
    /// attached Hub: its sessions' streams and machine cookies end, the removed machines' tunnels
    /// close with 1008 `machine_revoked` (the gate forgets its pin and exits), and the gates of
    /// machines it shared with another account are told its access went. A detached store (the
    /// command line) tells a running Hub the same on commit ([`hub_events`], and the grant
    /// channel for the shared machines). The Hub's last administrator is refused
    /// ([`AccountError::LastAdmin`]).
    ///
    /// Every machine the account reaches is locked ([`machine_grants::lock_machine`], in id
    /// order) before the account row, and the unshared ones are found under those locks: a grant
    /// or a join of one of them, which takes the same lock, either committed before (and the
    /// machine is shared) or waits for the deletion (2026-12-05, a finding of the independent
    /// review: a grant written between the read and the delete went with the machine).
    pub async fn delete(&self, name: &str) -> Result<Deleted, AccountError> {
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        admin_lock(&mut tx).await?;
        let id: Option<i64> = sqlx::query_scalar("SELECT id FROM accounts WHERE name = $1").bind(name).fetch_optional(&mut *tx).await.map_err(db)?;
        let Some(id) = id else { return Err(AccountError::NotFound) };
        let reached = machines_reached_by(&mut tx, id).await?;
        for machine in &reached {
            machine_grants::lock_machine(&mut tx, machine).await?;
        }
        let admin: Option<bool> = sqlx::query_scalar("SELECT is_admin FROM accounts WHERE id = $1 FOR UPDATE").bind(id).fetch_optional(&mut *tx).await.map_err(db)?;
        let Some(admin) = admin else { return Err(AccountError::NotFound) };
        if admin && other_admins(&mut tx, id).await? == 0 {
            return Err(AccountError::LastAdmin);
        }
        // A machine the account came to reach after the first read is not locked: it stays (its
        // allowlist row outlives the account) rather than go without its lock.
        let machines: Vec<OwnMachine> = machines_only_of(&mut tx, id).await?.into_iter().filter(|machine| reached.contains(&machine.machine_id)).collect();
        let shared: Vec<String> = sqlx::query_scalar("SELECT DISTINCT machine_id FROM machine_grants WHERE account_id = $1 AND revoked_at IS NULL ORDER BY machine_id")
            .bind(id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db)?
            .into_iter()
            .filter(|machine: &String| !machines.iter().any(|own| own.machine_id == *machine))
            .collect();
        let hashes: Vec<Vec<u8>> = sqlx::query_scalar("SELECT token_hash FROM account_sessions WHERE account_id = $1 AND revoked_at IS NULL").bind(id).fetch_all(&mut *tx).await.map_err(db)?;
        for machine in &machines {
            sqlx::query("DELETE FROM device_allowlist WHERE device_id = $1").bind(&machine.machine_id).execute(&mut *tx).await.map_err(db)?;
            sqlx::query("DELETE FROM machine_join_tickets WHERE machine_id = $1").bind(&machine.machine_id).execute(&mut *tx).await.map_err(db)?;
            // Under the machine's lock no other account holds a live access here; the condition
            // keeps one anyway rather than delete it.
            sqlx::query("DELETE FROM machine_grants WHERE machine_id = $1 AND (account_id = $2 OR revoked_at IS NOT NULL)").bind(&machine.machine_id).bind(id).execute(&mut *tx).await.map_err(db)?;
        }
        sqlx::query("DELETE FROM account_sessions WHERE account_id = $1").bind(id).execute(&mut *tx).await.map_err(db)?;
        sqlx::query("DELETE FROM accounts WHERE id = $1").bind(id).execute(&mut *tx).await.map_err(db)?;
        let hashes: Vec<[u8; 32]> = hashes.into_iter().filter_map(|hash| <[u8; 32]>::try_from(hash.as_slice()).ok()).collect();
        if self.detached() {
            hub_events::sessions_ended(&mut tx, &hashes).await?;
            hub_events::machines_removed(&mut tx, &machines.iter().map(|machine| machine.machine_id.clone()).collect::<Vec<_>>()).await?;
            for machine in &shared {
                let change = machine_grants::Change { machine_id: machine.clone(), account_id: id, revoked: true, account_name: Some(name.to_owned()), by: Some(machine_grants::BY_ACCOUNT_DELETE.to_owned()) };
                machine_grants::notify(&mut tx, &change).await?;
            }
        }
        tx.commit().await.map_err(db)?;
        self.kick_sessions(&hashes);
        if let Some(hub) = self.hub.get() {
            for machine in &machines {
                if let Some(gate) = hub.tunnels().forget_machine(&machine.machine_id) {
                    let _ = gate.try_send(tunnel::ToGate::Close { why: tunnel::CLOSE_MACHINE_REVOKED, reason: "machine-revoked" });
                }
            }
            for machine in &shared {
                let (closed, told) = hub.tunnels().revoke_access(machine, id, name, "account deleted");
                log_info!("machine access revoked machine={machine} account_id={id} streams_closed={closed} gate_told={told} by=account-delete");
            }
        }
        log_info!("account deleted account_id={id} machines_removed={} sessions_ended={}", machines.len(), hashes.len());
        Ok(Deleted { account_id: id, machines, sessions: hashes.len() })
    }

    // ---- passkeys ----

    /// Creation options for registering a passkey of `account` through a live invitation: the
    /// account's registered credential ids are excluded (the authenticator refuses a duplicate).
    pub async fn register_options(&self, account: &str, invitation: &str) -> Result<webauthn_rs::prelude::CreationChallengeResponse, AccountError> {
        let rp = self.rp()?;
        let row = self.invited_account(account).await?;
        if passkeys::live_invitation(&self.pool, row.id, invitation, self.now_ms()).await?.map(|live| live.method) != Some(InvitationMethod::Passkey) {
            return Err(AccountError::Passkey(PasskeyError::InvitationInvalid));
        }
        let exclude: Vec<Vec<u8>> = passkeys::list(&self.pool, row.id).await?.into_iter().map(|passkey| passkey.credential_id).collect();
        let options = rp.start_registration(row.webauthn_user_id, &row.name, exclude).map_err(AccountError::Rp)?;
        Ok(options)
    }

    /// Finish a registration: the invitation must still be live and a passkey one, the crate must
    /// verify the credential, the name must be new for the account; the invitation is consumed
    /// last, so a refused registration leaves it usable.
    pub async fn register(&self, account: &str, invitation: &str, name: &str, request: &webauthn_rs::prelude::RegisterPublicKeyCredential) -> Result<PasskeyRow, AccountError> {
        let rp = self.rp()?;
        if !passkeys::valid_name(name) {
            return Err(AccountError::Passkey(PasskeyError::Invalid("the passkey name must be 1-64 characters without control characters".into())));
        }
        let row = self.invited_account(account).await?;
        if passkeys::live_invitation(&self.pool, row.id, invitation, self.now_ms()).await?.map(|live| live.method) != Some(InvitationMethod::Passkey) {
            return Err(AccountError::Passkey(PasskeyError::InvitationInvalid));
        }
        let passkey = rp.finish_registration(request).map_err(AccountError::Rp)?;
        let registered: Registration = webauthn::registration_of(&passkey).map_err(AccountError::Rp)?;
        let public_key: webauthn_rs::prelude::COSEKey = serde_json::from_value(registered.public_key.clone()).map_err(|e| AccountError::Database(format!("public_key: {e}")))?;
        let stored = passkeys::insert(
            &self.pool,
            &passkeys::NewPasskey {
                account_id: row.id,
                credential_id: registered.credential_id,
                credential: registered.credential,
                public_key,
                sign_count: i64::from(registered.counter),
                algorithm: registered.algorithm,
                transports: registered.transports,
                user_verified: registered.user_verified,
                backup_eligible: registered.backup_eligible,
                backup_state: registered.backup_state,
                name: name.trim().to_owned(),
            },
        )
        .await?;
        if let Err(error) = passkeys::consume_invitation(&self.pool, row.id, invitation, self.now_ms(), InvitationMethod::Passkey).await
            && error == PasskeyError::InvitationInvalid
        {
            // Used between the check above and now: the row just inserted goes again.
            let _ = passkeys::delete(&self.pool, row.id, stored.id).await;
            return Err(AccountError::Passkey(PasskeyError::InvitationInvalid));
        }
        log_info!("passkey registered account_id={} passkey_id={} algorithm={} backup_eligible={}", row.id, stored.id, stored.algorithm, stored.backup_eligible);
        Ok(stored)
    }

    /// The person holding a password invitation sets the account's password at the link
    /// (2026-12-06, `POST /api/v0/invitation/password`): the invitation must be live and a
    /// password one; the new Argon2id hash and the lockout reset as [`Accounts::set_password`];
    /// every live session of the account ends, as an administrator's overwrite ends them, since the
    /// password is new; and the invitation is consumed in the same transaction, so it answers once
    /// and a refused use changes nothing.
    pub async fn password_through_invitation(&self, account: &str, invitation: &str, password: &str) -> Result<AccountSummary, AccountError> {
        if let Some(problem) = password_problem(password) {
            return Err(AccountError::Invalid(problem.into()));
        }
        let row = self.invited_account(account).await?;
        // Read before the hash: an invitation that is not live, or not a password one, is refused
        // without paying for an Argon2id hash.
        if passkeys::live_invitation(&self.pool, row.id, invitation, self.now_ms()).await?.map(|live| live.method) != Some(InvitationMethod::Password) {
            return Err(AccountError::Passkey(PasskeyError::InvitationInvalid));
        }
        let hash = self.hash(password).await?;
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        store_password_in(&mut tx, row.id, &hash).await?;
        let ended = self.end_sessions_in(&mut tx, row.id, None).await?;
        passkeys::consume_invitation(&mut *tx, row.id, invitation, self.now_ms(), InvitationMethod::Password).await?;
        tx.commit().await.map_err(db)?;
        self.kick_sessions(&ended);
        log_info!("account password set through an invitation account_id={} sessions_ended={}", row.id, ended.len());
        self.summary(row.id).await?.ok_or(AccountError::NotFound)
    }

    /// What a live invitation for the account does and until when, for the page that opens a
    /// link ([`crate::passkeys::live_invitation`]); `None` when there is none.
    pub async fn live_invitation(&self, account: &str, invitation: &str) -> Result<Option<passkeys::LiveInvitation>, AccountError> {
        let row = self.invited_account(account).await?;
        Ok(passkeys::live_invitation(&self.pool, row.id, invitation, self.now_ms()).await?)
    }

    /// Creation options for signing in: the challenge the browser passes to
    /// `navigator.credentials.get`.
    pub async fn sign_in_options(&self) -> Result<webauthn_rs::prelude::RequestChallengeResponse, AccountError> {
        let rp = self.rp()?;
        // The web asks without an account name: a discoverable sign-in needs no list; the test
        // policy's allow-list flow offers every stored passkey instead.
        let allow = if rp.policy().discoverable_login {
            Vec::new()
        } else {
            passkeys::every(&self.pool).await?.iter().map(|row| PasskeyRowCredential::new(row.credential.clone()).map_err(AccountError::Rp)).collect::<Result<Vec<_>, _>>()?
        };
        rp.start_authentication(&allow).map_err(AccountError::Rp)
    }

    /// Verify an assertion and mint the web session: the credential id names the stored passkey,
    /// the user handle (a discoverable sign-in) names the same account, the crate verifies the
    /// signature, the counter and the user verification; the account must not be disabled.
    pub async fn sign_in_with_passkey(&self, ip: IpAddr, request: &webauthn_rs::prelude::PublicKeyCredential, keep: bool, client: Option<&str>) -> Result<Login, AccountError> {
        let rp = self.rp()?;
        let refused = |what: &str| {
            log_info!("passkey sign-in refused reason={what}");
            AccountError::Rp(RpError::Verification(what.into()))
        };
        let stored = passkeys::by_credential_id(&self.pool, request.get_credential_id()).await?.ok_or_else(|| refused("unknown_credential"))?;
        let row = self.by_name_id(stored.account_id).await?.ok_or_else(|| refused("unknown_credential"))?;
        if rp.policy().discoverable_login {
            match request.get_user_unique_id() {
                Some(handle) if handle == row.webauthn_user_id.as_bytes() => {}
                Some(_) => return Err(refused("user_handle_mismatch")),
                None => return Err(refused("user_handle_missing")),
            }
        }
        if row.disabled_at_ms.is_some() {
            log_info!("passkey sign-in refused reason=account_disabled account_id={}", row.id);
            return Err(AccountError::Disabled);
        }
        let credential = PasskeyRowCredential::new(stored.credential.clone()).map_err(AccountError::Rp)?;
        let result = rp.finish_authentication(request, &credential).map_err(|e| {
            log_info!("passkey sign-in refused account_id={} reason=verification", row.id);
            AccountError::Rp(e)
        })?;
        self.record_assertion(row.id, &stored, result, "sign-in").await?;
        log_info!("passkey sign-in ok account_id={} passkey_id={} keep={}", row.id, stored.id, keep);
        let mut login = self.mint_session(&row, keep, client, ip).await?;
        login.factor = Some("passkey");
        Ok(login)
    }

    /// The counter rule of a verified assertion and what it records (the sign-in's and the
    /// proof's): the crate compared the counter with the credential its state held when the
    /// challenge was issued, the stored counter is the authority (two assertions in flight must
    /// not both pass on one step of the authenticator), with the crate's rule that a zero on
    /// either side skips the check. `what` names the flow in the log.
    async fn record_assertion(&self, account_id: i64, stored: &PasskeyRow, result: webauthn_rs::prelude::AuthenticationResult, what: &str) -> Result<(), AccountError> {
        let counter = i64::from(result.counter());
        if (counter > 0 || stored.sign_count > 0) && counter <= stored.sign_count {
            log_info!("passkey {what} refused account_id={account_id} passkey_id={} reason=counter", stored.id);
            return Err(AccountError::Rp(RpError::Verification("counter".into())));
        }
        passkeys::record_sign_in(&self.pool, stored.id, counter, result.backup_eligible(), result.backup_state(), self.now_ms()).await?;
        Ok(())
    }

    /// Options for proving the signed-in session `session_hash` with a passkey (the owner's rule
    /// of 2026-12-03 20:35; `GET /api/v0/prove/options`): the account's registered passkeys are
    /// the allow-list, and the challenge is bound to that session (five minutes, one use). 409
    /// `no_passkey` when the account has none: an authenticator code proves it, or it registers
    /// one first.
    pub async fn prove_options(&self, account_id: i64, session_hash: &[u8; 32]) -> Result<webauthn_rs::prelude::RequestChallengeResponse, AccountError> {
        let rp = self.rp()?;
        let rows = passkeys::list(&self.pool, account_id).await?;
        if rows.is_empty() {
            return Err(AccountError::Passkey(PasskeyError::NoPasskey));
        }
        let allow = rows.iter().map(|row| PasskeyRowCredential::new(row.credential.clone()).map_err(AccountError::Rp)).collect::<Result<Vec<_>, _>>()?;
        rp.start_proof(&allow, session_hash).map_err(AccountError::Rp)
    }

    /// Prove the signed-in session `session_hash` with a passkey assertion (the owner's rule of
    /// 2026-12-03 20:35; `POST /api/v0/prove` with `{ assertion }`): the credential must be the
    /// account's own, the challenge the one issued to this session and unused, and the crate
    /// verifies the signature, the origin and the counter as it does for a sign-in
    /// ([`Self::record_assertion`]). Nothing is counted on the lock ladder: an assertion cannot
    /// be guessed, and the challenge was single use.
    pub async fn prove_with_passkey(&self, account_id: i64, session_hash: &[u8; 32], request: &webauthn_rs::prelude::PublicKeyCredential) -> Result<(), AccountError> {
        let rp = self.rp()?;
        let refused = |what: &str| {
            log_info!("passkey proof refused account_id={account_id} reason={what}");
            AccountError::Rp(RpError::Verification(what.into()))
        };
        let stored = passkeys::by_credential_id(&self.pool, request.get_credential_id()).await?.ok_or_else(|| refused("unknown_credential"))?;
        if stored.account_id != account_id {
            return Err(refused("not_your_passkey"));
        }
        let result = rp.finish_proof(request, session_hash).map_err(|e| {
            log_info!("passkey proof refused account_id={account_id} passkey_id={} reason=challenge_or_verification", stored.id);
            AccountError::Rp(e)
        })?;
        self.record_assertion(account_id, &stored, result, "proof").await?;
        log_info!("passkey proof ok account_id={account_id} passkey_id={}", stored.id);
        Ok(())
    }

    /// Remove one of the account's passkeys: the account itself, after a single-use proof
    /// (`DELETE /api/v0/passkeys/{id}`), for a device it no longer holds. The last way to sign
    /// in stays - an account keeps a passkey, or its password with the authenticator app on -
    /// else 409 `passkey_last`. Answers the passkey's name, for the audit record.
    pub async fn remove_passkey(&self, account_id: i64, id: i64) -> Result<String, AccountError> {
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        // The account's row is locked, so two removals at once judge the same list.
        sqlx::query("SELECT id FROM accounts WHERE id = $1 FOR UPDATE").bind(account_id).execute(&mut *tx).await.map_err(db)?;
        let removed: Option<String> = sqlx::query_scalar("DELETE FROM passkeys WHERE id = $1 AND account_id = $2 RETURNING name").bind(id).bind(account_id).fetch_optional(&mut *tx).await.map_err(db)?;
        let Some(name) = removed else {
            tx.rollback().await.map_err(db)?;
            return Err(AccountError::Passkey(PasskeyError::NotFound));
        };
        let keeps_a_way: bool = sqlx::query_scalar("SELECT (SELECT count(*) FROM passkeys WHERE account_id = $1) > 0 OR (password_hash IS NOT NULL AND totp_enabled) FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        if !keeps_a_way {
            tx.rollback().await.map_err(db)?;
            return Err(AccountError::Passkey(PasskeyError::LastPasskey));
        }
        tx.commit().await.map_err(db)?;
        log_info!("passkey removed account_id={account_id} passkey_id={id}");
        Ok(name)
    }

    /// The passkeys of the signed-in account (the Sign-in security page lists them).
    pub async fn passkeys_of(&self, account_id: i64) -> Result<Vec<PasskeyRow>, AccountError> {
        Ok(passkeys::list(&self.pool, account_id).await?)
    }

    async fn by_name_id(&self, id: i64) -> Result<Option<AccountRow>, AccountError> {
        let Some(name): Option<String> = sqlx::query_scalar("SELECT name FROM accounts WHERE id = $1").bind(id).fetch_optional(&self.pool).await.map_err(|e| AccountError::Database(e.to_string()))? else {
            return Ok(None);
        };
        self.by_name(&name).await
    }

    /// Every account, by id.
    pub async fn list(&self) -> Result<Vec<AccountSummary>, AccountError> {
        let rows: Vec<SummaryRow> = sqlx::query_as(
            "SELECT a.id, a.name, a.password_hash IS NOT NULL, a.failed_logins, a.lock_level, \
                    floor(extract(epoch FROM a.locked_until) * 1000)::bigint, \
                    floor(extract(epoch FROM a.created_at) * 1000)::bigint, \
                    floor(extract(epoch FROM a.disabled_at) * 1000)::bigint, \
                    a.is_admin, a.totp_enabled, (SELECT count(*) FROM passkeys p WHERE p.account_id = a.id)::bigint \
             FROM accounts a ORDER BY a.id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| AccountError::Database(e.to_string()))?;
        Ok(rows.into_iter().map(AccountSummary::from_row).collect())
    }

    async fn summary(&self, id: i64) -> Result<Option<AccountSummary>, AccountError> {
        let row: Option<SummaryRow> = sqlx::query_as(
            "SELECT a.id, a.name, a.password_hash IS NOT NULL, a.failed_logins, a.lock_level, \
                    floor(extract(epoch FROM a.locked_until) * 1000)::bigint, \
                    floor(extract(epoch FROM a.created_at) * 1000)::bigint, \
                    floor(extract(epoch FROM a.disabled_at) * 1000)::bigint, \
                    a.is_admin, a.totp_enabled, (SELECT count(*) FROM passkeys p WHERE p.account_id = a.id)::bigint \
             FROM accounts a WHERE a.id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| AccountError::Database(e.to_string()))?;
        Ok(row.map(AccountSummary::from_row))
    }

    /// Disable or re-enable an account. A disable ends its sessions (the rows are revoked, so
    /// enabling the account again brings none of them back) with their streams and machine
    /// cookies, through the attached Hub or, from the command line, through a running Hub told on
    /// commit ([`hub_events`]); it ends its live invitations too, and the account cannot sign in.
    pub async fn set_disabled(&self, name: &str, disabled: bool) -> Result<AccountSummary, AccountError> {
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let mut tx = self.pool.begin().await.map_err(db)?;
        // A disable moves the credential epoch like a password change: a sign-in in flight is
        // refused as `credentials_changed` even if the account is enabled again before it mints.
        let id: Option<i64> = sqlx::query_scalar("UPDATE accounts SET disabled_at = CASE WHEN $2 THEN now() ELSE NULL END, credential_epoch = credential_epoch + CASE WHEN $2 THEN 1 ELSE 0 END WHERE name = $1 RETURNING id")
            .bind(name)
            .bind(disabled)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
        let Some(id) = id else { return Err(AccountError::NotFound) };
        if disabled {
            // Its live invitations end with it (the rows stay, as a record of what was issued):
            // a passkey registered while it is disabled would sign in once it is enabled again.
            sqlx::query("UPDATE account_invitations SET expires_at = to_timestamp($2::double precision / 1000.0) WHERE account_id = $1 AND used_at IS NULL AND expires_at > to_timestamp($2::double precision / 1000.0)")
                .bind(id)
                .bind(self.now_ms() as i64)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        let hashes = if disabled { self.end_sessions_in(&mut tx, id, None).await? } else { Vec::new() };
        tx.commit().await.map_err(db)?;
        self.kick_sessions(&hashes);
        log_info!("account {} account_id={}", if disabled { "disabled" } else { "enabled" }, id);
        self.summary(id).await?.ok_or(AccountError::NotFound)
    }

    /// The session rows of an account, the revoked ones too until pruned (`account sessions`).
    pub async fn sessions_of(&self, name: &str) -> Result<Vec<SessionRow>, AccountError> {
        let row = self.by_name(name).await?.ok_or(AccountError::NotFound)?;
        Ok(sessions::list(&self.pool, row.id, false, self.now_ms()).await?)
    }

    /// The live sessions of the signed-in account `account_id`: what the account lists to tell
    /// them apart and to end one of them (2026-12-16). An administrator lists another account's
    /// through [`Self::sessions_of`].
    pub async fn own_sessions(&self, account_id: i64) -> Result<Vec<SessionRow>, AccountError> {
        Ok(sessions::list(&self.pool, account_id, true, self.now_ms()).await?)
    }

    /// The signed-in session `hash` proved a second factor from `ip` and asked to trust this
    /// device (2026-12-16: the remembered proof, seven days, kept with the session's row). The
    /// trust covers that address until the answer's first element; the session lives at least
    /// until the second ([`sessions::carried_until`]), so the caller sends the cookie again with
    /// that life. `BadCredentials` when no live session carried the hash.
    pub async fn trust_device(&self, hash: &[u8; 32], ip: IpAddr) -> Result<(u64, u64), AccountError> {
        let now = self.now_ms();
        let trusted_until = now + proofs::TRUSTED_WINDOW_MS;
        let session_end = sessions::trust(&self.pool, hash, ip, trusted_until, now).await?.ok_or(AccountError::BadCredentials)?;
        log_info!("device trusted token_hash_prefix={} until_ms={trusted_until}", sessions::hex(&hash[..8]));
        Ok((trusted_until, session_end))
    }

    /// End another live session `hash` of the account `account_id`, from the account's own list
    /// (2026-12-16); `false` when no live row of that account carried the hash (another
    /// account's, already ended, or unknown: the route answers them alike). What the session's
    /// machine streams and cookies had opened closes at once, as after a logout.
    pub async fn revoke_own_session(&self, account_id: i64, hash: &[u8; 32]) -> Result<bool, AccountError> {
        let revoked = sessions::revoke_of(&self.pool, account_id, hash).await?;
        self.kick_session(hash);
        if revoked {
            log_info!("session ended by its account account_id={account_id} token_hash_prefix={}", sessions::hex(&hash[..8]));
        }
        Ok(revoked)
    }

    /// End every other live session of the account (2026-12-16, later the same day): the one
    /// button of the Sessions card for a lost phone, the asking session staying. The hashes
    /// ended, each with its machine streams and cookies closed at once, as after
    /// [`Self::revoke_own_session`].
    pub async fn revoke_own_other_sessions(&self, account_id: i64, keep: &[u8; 32]) -> Result<Vec<[u8; 32]>, AccountError> {
        let ended = sessions::revoke_others_of(&self.pool, account_id, keep).await?;
        self.kick_sessions(&ended);
        if !ended.is_empty() {
            log_info!("sessions ended by their account account_id={account_id} count={}", ended.len());
        }
        Ok(ended)
    }

    /// Revoke the session whose token hash (hex) is given; `false` when no live row matched. A
    /// Hub attached to this store also closes the session's streams and machine cookies; the
    /// `account revoke-session` subcommand runs without one and tells a running Hub on commit
    /// ([`hub_events`]).
    pub async fn revoke_session(&self, token_hash_hex: &str) -> Result<bool, AccountError> {
        let db = |e: sqlx::Error| AccountError::Database(e.to_string());
        let hash: [u8; 32] = decode_hex32(token_hash_hex).ok_or_else(|| AccountError::Invalid("the session id must be 64 hex characters".into()))?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let revoked = sqlx::query("UPDATE account_sessions SET revoked_at = now() WHERE token_hash = $1 AND revoked_at IS NULL").bind(hash.as_slice()).execute(&mut *tx).await.map_err(db)?.rows_affected() > 0;
        if revoked && self.detached() {
            hub_events::sessions_ended(&mut tx, &[hash]).await?;
        }
        tx.commit().await.map_err(db)?;
        self.kick_session(&hash);
        if revoked {
            log_info!("session revoked token_hash_prefix={}", &token_hash_hex[..8.min(token_hash_hex.len())]);
        }
        Ok(revoked)
    }
}

/// The advisory lock every change of who is an administrator takes for its transaction (the
/// first account's promotion, a demotion, a deletion), so two of them never both see an
/// administrator the other is removing.
const ADMIN_LOCK_KEY: i64 = 0x4452_435f_4144_4d;

async fn admin_lock(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Result<(), AccountError> {
    sqlx::query("SELECT pg_advisory_xact_lock($1)").bind(ADMIN_LOCK_KEY).execute(&mut **tx).await.map(|_| ()).map_err(|e| AccountError::Database(e.to_string()))
}

/// The administrators other than `account_id`, disabled ones included.
async fn other_admins(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, account_id: i64) -> Result<i64, AccountError> {
    sqlx::query_scalar("SELECT count(*) FROM accounts WHERE is_admin AND id <> $1").bind(account_id).fetch_one(&mut **tx).await.map_err(|e| AccountError::Database(e.to_string()))
}

/// The machines an account reaches (`$1`): a live access, a join ticket of its that a machine
/// took, an allowlist row its name added.
const REACHED: &str = "WITH me AS (SELECT a.id, a.name FROM accounts a WHERE a.id = $1), mine AS ( \
         SELECT g.machine_id FROM machine_grants g WHERE g.account_id = $1 AND g.revoked_at IS NULL \
         UNION SELECT t.machine_id FROM machine_join_tickets t WHERE t.account_id = $1 AND t.machine_id IS NOT NULL \
         UNION SELECT d.device_id FROM device_allowlist d, me WHERE d.added_by = me.name AND d.revoked_at IS NULL \
     ) ";

/// The ids of every machine the account reaches ([`REACHED`]), in id order: what its deletion
/// locks.
async fn machines_reached_by(conn: &mut sqlx::PgConnection, account_id: i64) -> Result<Vec<String>, AccountError> {
    sqlx::query_scalar(&format!("{REACHED} SELECT machine_id FROM mine ORDER BY machine_id"))
        .bind(account_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| AccountError::Database(e.to_string()))
}

/// See [`Accounts::machines_only_of`]. A machine without a live allowlist row is listed with an
/// empty label.
async fn machines_only_of(conn: &mut sqlx::PgConnection, account_id: i64) -> Result<Vec<OwnMachine>, AccountError> {
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(&format!(
        "{REACHED} SELECT mine.machine_id, d.label FROM mine \
         LEFT JOIN device_allowlist d ON d.device_id = mine.machine_id AND d.revoked_at IS NULL \
         WHERE NOT EXISTS (SELECT 1 FROM machine_grants g WHERE g.machine_id = mine.machine_id AND g.account_id <> $1 AND g.revoked_at IS NULL) \
           AND NOT EXISTS (SELECT 1 FROM machine_join_tickets t WHERE t.machine_id = mine.machine_id AND t.account_id <> $1 AND t.confirmed_at_ms IS NULL AND t.used_at_ms IS NOT NULL) \
         ORDER BY mine.machine_id"
    ))
    .bind(account_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| AccountError::Database(e.to_string()))?;
    Ok(rows.into_iter().map(|(machine_id, label)| OwnMachine { machine_id, label: label.unwrap_or_default() }).collect())
}

/// Store a password hash for the account inside `tx`: the lockout reset and the credential
/// epoch moved, so a sign-in that read the account before ([`Accounts::mint_session`]) mints
/// nothing.
async fn store_password_in(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, account_id: i64, hash: &str) -> Result<(), AccountError> {
    let done = sqlx::query("UPDATE accounts SET password_hash = $2, failed_logins = 0, lock_level = 0, locked_until = NULL, credential_epoch = credential_epoch + 1 WHERE id = $1")
        .bind(account_id)
        .bind(hash)
        .execute(&mut **tx)
        .await
        .map_err(|e| AccountError::Database(e.to_string()))?;
    if done.rows_affected() != 1 {
        return Err(AccountError::NotFound);
    }
    log_info!("account password set account_id={account_id}");
    Ok(())
}

/// The columns of [`AccountSummary`] as the summary queries select them.
type SummaryRow = (i64, String, bool, i16, i16, Option<i64>, i64, Option<i64>, bool, bool, i64);

impl AccountSummary {
    fn from_row((id, name, has_password, failed_logins, lock_level, locked_until_ms, created_at_ms, disabled_at_ms, admin, totp_enabled, passkeys): SummaryRow) -> Self {
        AccountSummary { id, name, has_password, failed_logins, lock_level, locked_until_ms, created_at_ms, disabled_at_ms, admin, totp_enabled, passkeys }
    }
}

/// The 64 hex characters of a session's token hash, as the routes name a session (2026-12-16).
pub(crate) fn decode_hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_durations_grow_exponentially_and_stop_at_a_day() {
        assert_eq!(lock_duration_ms(1), 15 * 60_000);
        assert_eq!(lock_duration_ms(2), 60 * 60_000);
        assert_eq!(lock_duration_ms(3), 24 * 60 * 60_000);
        assert_eq!(lock_duration_ms(9), 24 * 60 * 60_000);
    }

    #[test]
    fn the_production_policy_is_the_pairing_cost_and_verifies() {
        let hash = hash_password(PasswordPolicy::PAIRING, "correct horse battery staple").unwrap();
        assert!(hash.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "{hash}");
        assert!(verify_password("correct horse battery staple", &hash));
        assert!(!verify_password("correct horse battery stapler", &hash));
        // A hash of another cost verifies under its own parameters.
        let cheap = hash_password(PasswordPolicy::TEST, "cheap-password-1").unwrap();
        assert!(cheap.starts_with("$argon2id$v=19$m=8,t=1,p=1$"), "{cheap}");
        assert!(verify_password("cheap-password-1", &cheap));
        assert!(!verify_password("cheap-password-1", "$argon2id$v=19$m=8,t=1,p=1$b3Jpb3Jpb3Jpb3Jpb3Jpb3Jpb3Jpbw$RdescudvJCsgt3ub+b+dWRWJTmaaJObG"));

        assert!(!verify_password("x", "not-a-phc-string"));
        assert!(!verify_password("x", ""));

        assert_ne!(hash_password(PasswordPolicy::TEST, "same-password-1").unwrap(), hash_password(PasswordPolicy::TEST, "same-password-1").unwrap(), "every hash has its own salt");
    }

    #[test]
    fn name_and_password_rules() {
        assert!(valid_name("demo") && valid_name("alice-2.ex") && !valid_name("") && !valid_name("-lead") && !valid_name("with space") && !valid_name(&"a".repeat(65)));
        assert_eq!(password_problem("short"), Some("the password must be at least 12 characters"));
        assert_eq!(password_problem("twelve-chars"), None);
        assert_eq!(password_problem(&"p".repeat(1025)), Some("the password must be at most 1024 bytes"));
        assert_eq!(password_problem("twelve-chars\n"), Some("the password must not contain control characters"));
    }

    #[test]
    fn errors_map_to_status_codes() {
        let cases = [
            (AccountError::BadCredentials, 401, "bad_credentials", None),
            (AccountError::Locked { retry_after_ms: 900_000 }, 423, "locked", Some(900_000)),
            (AccountError::Disabled, 403, "account_disabled", None),
            (AccountError::RateLimited { retry_after_ms: 5_000 }, 429, "rate_limited", Some(5_000)),
            (AccountError::Busy { retry_after_ms: 1_000 }, 429, "busy", Some(1_000)),
            (AccountError::Unavailable, 503, "accounts_unavailable", None),
            (AccountError::Invalid("x".into()), 400, "invalid_request", None),
            (AccountError::Exists, 409, "account_exists", None),
            (AccountError::NotFound, 404, "account_not_found", None),
            (AccountError::Database("x".into()), 500, "internal", None),
        ];
        for (error, status, code, retry) in cases {
            assert_eq!((error.status(), error.code(), error.retry_after_ms()), (status, code, retry), "{error:?}");
        }
        assert_eq!(AccountError::Locked { retry_after_ms: 900_000 }.message(), "Locked; try again in 15 minutes");
    }

    #[test]
    fn the_rate_limiter_allows_ten_a_minute_per_peer_then_refuses() {
        let limiter = LoginLimiter::default();
        let a: IpAddr = "10.0.0.1".parse().unwrap();
        let b: IpAddr = "10.0.0.2".parse().unwrap();
        for i in 0..LOGIN_ATTEMPTS_PER_MINUTE {
            assert_eq!(limiter.check(a, i as u64 * 1000), Ok(()));
        }
        assert_eq!(limiter.check(a, 10_000), Err(50_000), "the window closes until the oldest attempt is a minute old");
        assert_eq!(limiter.check(b, 10_000), Ok(()), "another peer has its own window");
        // The window slides: one old attempt leaves per second, so every new one below is
        // admitted until the ten are back, and the next refusal counts from the oldest left.
        assert_eq!(limiter.check(a, 61_000), Ok(()), "the attempt at 0 s left the window");
        assert_eq!(limiter.check(a, 61_500), Ok(()), "the attempt at 1 s left the window");
        assert_eq!(limiter.check(a, 62_000), Ok(()), "the attempt at 2 s left the window");
        assert_eq!(limiter.check(a, 62_100), Err(900), "ten again; the oldest left is the attempt at 3 s, a minute old at 63 s");
    }

    #[test]
    fn the_rate_limiter_fails_open_when_its_table_is_full() {
        let limiter = LoginLimiter::default();
        for i in 0..RATE_TABLE_CAP {
            let ip: IpAddr = std::net::Ipv4Addr::from((i as u32) + 1).into();
            assert_eq!(limiter.check(ip, 0), Ok(()));
        }
        let extra: IpAddr = "127.0.0.1".parse().unwrap();
        assert_eq!(limiter.check(extra, 0), Ok(()), "admitted without counting");
        assert!(limiter.lock().get(&extra).is_none());
        assert_eq!(limiter.check(extra, 0), Ok(()));
    }
}
