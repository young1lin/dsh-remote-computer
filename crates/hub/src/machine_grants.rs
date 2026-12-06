//! The grants that let an account open a machine's official page through its gate
//! (page-tunnel/0, `docs/implement/hub-tunnel-v0-2026-12-03.md`): the table `machine_grants`
//! (`migrations/0001_init.sql`) and the SQL that grants, revokes, looks up and lists its rows.
//!
//! The Hub command line (`dsh-remote-hub machine grant|revoke`) writes the table from its own
//! process, like `device allow`; the running Hub reads the newest row of a (machine, account)
//! pair on every relayed request, so a change holds from the next request without a restart.
//! Each change NOTIFYs the channel `machine_grants` so the Hub ends the live streams of a
//! revoked pair at once ([`crate::tunnel::Tunnels::on_grant_change]).
//!
//! No row means no access. A revoked row stays as history and the newest row of a pair decides:
//! granted while its `revoked_at` is NULL, revoked once it is set, until a newer
//! grant row is added. A grant has a lifetime (owner decision of 2026-12-03 21:10):
//! `expires_at_ms`, NULL for never; past it the pair answers `grant_expired` until the owning
//! account renews it ([`renew`]) or the machine joins again. A revoked pair answers
//! `access_revoked` and stays so: nothing renews it, the machine has to leave and join again
//! (the evening decision of 2026-12-03). There are no permission levels (the same decision): a
//! row is an access or it is not. Without PostgreSQL the Hub keeps the grants in memory
//! ([`crate::tunnel::Tunnels`]); the command line needs the database.

use serde::Serialize;
use sqlx::postgres::{PgListener, PgPool};

use crate::store::StoreError;
use crate::{log_info, log_warn};

/// The PostgreSQL channel a grant change notifies.
pub const CHANNEL: &str = "machine_grants";
/// [`Change::by`] of an access that ended because its account was deleted from the command line
/// (`accounts::Accounts::delete`): the row went with the account, and the Hub's listener tells
/// the gate.
pub const BY_ACCOUNT_DELETE: &str = "account-delete";
/// Longest machine id: a hello's device id (`MAX_HELLO_FIELD_LEN`).
pub const MAX_MACHINE_ID_CHARS: usize = 256;
/// The lifetimes a grant may be given (days), the owner's list of 2026-12-03 21:10; `None`
/// of [`expires_after`] is never.
pub const LIFETIME_DAYS: [u32; 4] = [7, 30, 90, 365];
/// The lifetime a confirmation takes when the page names none.
pub const DEFAULT_DAYS: u32 = 90;

/// The expiry (ms) of a grant written at `now_ms` for `days`, or never (`None`) for `None`.
pub fn expires_after(days: Option<u32>, now_ms: u64) -> Option<i64> {
    days.map(|days| now_ms.saturating_add(u64::from(days) * 86_400_000).min(i64::MAX as u64) as i64)
}

/// Whether a grant with `expires_at_ms` is past at `now_ms` (never expires: `None`).
pub fn is_expired(expires_at_ms: Option<i64>, now_ms: u64) -> bool {
    expires_at_ms.is_some_and(|expires| expires <= now_ms as i64)
}

/// One row of `machine_grants` as the command line lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantRow {
    pub id: i64,
    pub machine_id: String,
    pub account_id: i64,
    /// The account's name (`None` when the account row is gone).
    pub account: Option<String>,
    pub granted_at_ms: i64,
    pub granted_by: Option<String>,
    pub revoked_at_ms: Option<i64>,
    pub revoked_by: Option<String>,
    /// When the grant expires (ms; `None`: never). Past it the pair decides [`Decision::Expired`].
    pub expires_at_ms: Option<i64>,
}

/// What the newest row of a (machine, account) pair says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// A live grant: the account has access, until `expires_at_ms` (`None`: never). A live
    /// stream opened under it ends then, unless the account renews it first.
    Granted { expires_at_ms: Option<i64> },
    /// The newest row is a revoked grant: the account's access was revoked (`access_revoked`).
    Revoked,
    /// A live grant whose lifetime ended: refused as `grant_expired` until renewed.
    Expired,
    /// No row at all: the account never had access.
    None,
}

/// One live grant of an account as the machine list reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountGrant {
    pub machine_id: String,
    /// ms since the epoch; `None`: never.
    pub expires_at_ms: Option<i64>,
}

/// The payload of a NOTIFY on `CHANNEL`: what changed, for the Hub's live streams and for
/// the `access-revoked` frame the machine's gate is told. `account_name` (the display name)
/// is optional on the wire so a payload of before this change still parses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub machine_id: String,
    pub account_id: i64,
    pub revoked: bool,
    #[serde(default)]
    pub account_name: Option<String>,
    /// Who wrote the row (`web`, `machine`: this Hub, which closes the streams and tells the
    /// gate itself; anything else, or absent: the command line, so the Hub's listener does it).
    #[serde(default)]
    pub by: Option<String>,
}

/// The shape a machine id must have on the command line: 1..=256 printable ASCII characters,
/// no spaces (it is a device id and a Host label).
pub fn check_machine_id(machine_id: &str) -> Result<(), String> {
    if machine_id.is_empty() || machine_id.len() > MAX_MACHINE_ID_CHARS {
        return Err(format!("the machine id must be 1 to {MAX_MACHINE_ID_CHARS} characters"));
    }
    if !machine_id.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("the machine id must be printable ASCII without spaces (it is a device id)".to_owned());
    }
    Ok(())
}

/// The id of the account named `name`.
pub async fn account_id(pool: &PgPool, name: &str) -> Result<Option<i64>, StoreError> {
    let id = sqlx::query_scalar::<_, i64>("SELECT id FROM accounts WHERE name = $1")
        .bind(name)
        .fetch_optional(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(id)
}

/// The newest row of the pair (`Decision::None` without any) at `now_ms`: a live row past
/// its lifetime is [`Decision::Expired`].
pub async fn lookup(pool: &PgPool, machine_id: &str, account_id: i64, now_ms: u64) -> Result<Decision, StoreError> {
    let row = sqlx::query_as::<_, (bool, Option<i64>)>("SELECT revoked_at IS NOT NULL, expires_at_ms FROM machine_grants WHERE machine_id = $1 AND account_id = $2 ORDER BY id DESC LIMIT 1")
        .bind(machine_id)
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(match row {
        None => Decision::None,
        Some((false, expires_at_ms)) if is_expired(expires_at_ms, now_ms) => Decision::Expired,
        Some((false, expires_at_ms)) => Decision::Granted { expires_at_ms },
        Some((true, _)) => Decision::Revoked,
    })
}
/// Every live grant of an account (an expired one included: the list shows it as expired),
/// by machine id.
pub async fn of_account(pool: &PgPool, account_id: i64) -> Result<Vec<AccountGrant>, StoreError> {
    let rows = sqlx::query_as::<_, (String, Option<i64>)>("SELECT machine_id, expires_at_ms FROM machine_grants WHERE account_id = $1 AND revoked_at IS NULL ORDER BY machine_id")
        .bind(account_id)
        .fetch_all(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(rows.into_iter().map(|(machine_id, expires_at_ms)| AccountGrant { machine_id, expires_at_ms }).collect())
}

/// Grant access to `machine_id` to the account until `expires_at_ms` (`None`: never): the
/// pair's live row (if any) is revoked and a new live row is written, in one transaction that
/// ends with the NOTIFY. There is no level (the owner's decision of 2026-12-03: the Hub
/// forwards DSH and nothing more).
pub async fn grant(pool: &PgPool, machine_id: &str, account_id: i64, by: Option<&str>, expires_at_ms: Option<i64>) -> Result<GrantRow, StoreError> {
    let db = |e: sqlx::Error| StoreError::Database(e.to_string());
    let mut tx = pool.begin().await.map_err(db)?;
    let id = grant_in(&mut tx, machine_id, account_id, by, expires_at_ms).await?;
    tx.commit().await.map_err(db)?;
    get(pool, id).await?.ok_or_else(|| StoreError::Database("the grant row vanished right after it was written".to_owned()))
}

/// The namespace of the per-machine advisory locks: the first key of the two-key form, which
/// never meets the one-key form of the administrators' lock (`accounts::ADMIN_LOCK_KEY`).
const MACHINE_LOCK_SPACE: i32 = 0x4452_434d;

/// Take the transaction's lock on `machine_id` (2026-12-05, a finding of the independent review):
/// every write that gives an account access to a machine (a grant, a join) and an account's
/// deletion, which removes the machines only that account reaches, serialize on it, so the
/// deletion never decides a machine is unshared while another account is being given it.
/// Two machines whose ids hash alike share a lock, which only serializes more.
pub async fn lock_machine(conn: &mut sqlx::PgConnection, machine_id: &str) -> Result<(), StoreError> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2))")
        .bind(MACHINE_LOCK_SPACE)
        .bind(machine_id)
        .execute(&mut *conn)
        .await
        .map(|_| ())
        .map_err(|e| StoreError::Database(e.to_string()))
}

/// The body of [`grant`] inside a caller's transaction (the join confirmation writes the
/// grant and marks its ticket together): returns the new row's id. It takes the machine's lock
/// ([`lock_machine`]) first.
pub async fn grant_in(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, machine_id: &str, account_id: i64, by: Option<&str>, expires_at_ms: Option<i64>) -> Result<i64, StoreError> {
    let db = |e: sqlx::Error| StoreError::Database(e.to_string());
    lock_machine(tx, machine_id).await?;
    sqlx::query("UPDATE machine_grants SET revoked_at = now(), revoked_by = $3 WHERE machine_id = $1 AND account_id = $2 AND revoked_at IS NULL")
        .bind(machine_id)
        .bind(account_id)
        .bind(by)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let id: i64 = sqlx::query_scalar("INSERT INTO machine_grants (account_id, machine_id, granted_by, expires_at_ms) VALUES ($1, $2, $3, $4) RETURNING id")
        .bind(account_id)
        .bind(machine_id)
        .bind(by)
        .bind(expires_at_ms)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    notify(tx, &Change { machine_id: machine_id.to_owned(), account_id, revoked: false, account_name: None, by: None }).await?;
    Ok(id)
}

/// Revoke the pair's live grant; `None` when there was none (nothing changes, no NOTIFY).
pub async fn revoke(pool: &PgPool, machine_id: &str, account_id: i64, by: Option<&str>) -> Result<Option<GrantRow>, StoreError> {
    let db = |e: sqlx::Error| StoreError::Database(e.to_string());
    let mut tx = pool.begin().await.map_err(db)?;
    let id: Option<i64> = sqlx::query_scalar("UPDATE machine_grants SET revoked_at = now(), revoked_by = $3 WHERE machine_id = $1 AND account_id = $2 AND revoked_at IS NULL RETURNING id")
        .bind(machine_id)
        .bind(account_id)
        .bind(by)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
    match id {
        None => {
            tx.rollback().await.map_err(db)?;
            return Ok(None);
        }
        Some(id) => {
            // The display name rides along: the gate is told `access-revoked` with it.
            let account_name: Option<String> = sqlx::query_scalar("SELECT name FROM accounts WHERE id = $1").bind(account_id).fetch_optional(&mut *tx).await.map_err(db)?;
            notify(&mut tx, &Change { machine_id: machine_id.to_owned(), account_id, revoked: true, account_name, by: by.map(str::to_owned) }).await?;
            tx.commit().await.map_err(db)?;
            Ok(get(pool, id).await?)
        }
    }
}

/// Renew the pair's live grant: its lifetime becomes `expires_at_ms` (`None`: never). The
/// newest row is the one renewed, so a revoked pair renews nothing. `None` when there was
/// no live grant to renew. No NOTIFY: the relay reads the row on every request, and a renewal
/// never shortens a live grant (the route computes the new expiry from the later of now and
/// the current one).
pub async fn renew(pool: &PgPool, machine_id: &str, account_id: i64, expires_at_ms: Option<i64>, by: Option<&str>) -> Result<Option<GrantRow>, StoreError> {
    let id: Option<i64> = sqlx::query_scalar(
        "UPDATE machine_grants SET expires_at_ms = $3, granted_by = CASE WHEN $4::text IS NULL THEN granted_by ELSE $4 END WHERE id = (SELECT id FROM machine_grants WHERE machine_id = $1 AND account_id = $2 ORDER BY id DESC LIMIT 1) AND revoked_at IS NULL RETURNING id",
    )
    .bind(machine_id)
    .bind(account_id)
    .bind(expires_at_ms)
    .bind(by)
    .fetch_optional(pool)
    .await
    .map_err(|e| StoreError::Database(e.to_string()))?;
    match id {
        Some(id) => get(pool, id).await,
        None => Ok(None),
    }
}

/// The expiry of the pair's newest row, revoked or not (`None` without a row, or for a grant
/// that never ends): what a renewal is computed from.
pub async fn newest_expiry(pool: &PgPool, machine_id: &str, account_id: i64) -> Result<Option<i64>, StoreError> {
    let row: Option<Option<i64>> = sqlx::query_scalar("SELECT expires_at_ms FROM machine_grants WHERE machine_id = $1 AND account_id = $2 ORDER BY id DESC LIMIT 1")
        .bind(machine_id)
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(row.flatten())
}

/// Delete every grant row of a machine (the machine left, or its join was refused; the
/// owner's decision of 2026-12-03 21:10): the machine is gone, not revoked. Returns how many
/// rows went. No NOTIFY: the caller forgets the machine and closes its tunnel, which ends
/// its streams.
pub async fn delete_machine(pool: &PgPool, machine_id: &str) -> Result<u64, StoreError> {
    sqlx::query("DELETE FROM machine_grants WHERE machine_id = $1")
        .bind(machine_id)
        .execute(pool)
        .await
        .map(|done| done.rows_affected())
        .map_err(|e| StoreError::Database(e.to_string()))
}

/// Every live grant, by machine id then account name (`machine list`).
pub async fn list(pool: &PgPool) -> Result<Vec<GrantRow>, StoreError> {
    let rows = sqlx::query_as::<_, GrantQuery>("SELECT g.id, g.machine_id, g.account_id, a.name, (extract(epoch from g.granted_at) * 1000)::bigint, g.granted_by, (extract(epoch from g.revoked_at) * 1000)::bigint, g.revoked_by, g.expires_at_ms FROM machine_grants g LEFT JOIN accounts a ON a.id = g.account_id WHERE g.revoked_at IS NULL ORDER BY g.machine_id, a.name")
        .fetch_all(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(rows.into_iter().map(GrantRow::from).collect())
}

async fn get(pool: &PgPool, id: i64) -> Result<Option<GrantRow>, StoreError> {
    let row = sqlx::query_as::<_, GrantQuery>("SELECT g.id, g.machine_id, g.account_id, a.name, (extract(epoch from g.granted_at) * 1000)::bigint, g.granted_by, (extract(epoch from g.revoked_at) * 1000)::bigint, g.revoked_by, g.expires_at_ms FROM machine_grants g LEFT JOIN accounts a ON a.id = g.account_id WHERE g.id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(row.map(GrantRow::from))
}

pub(crate) async fn notify(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, change: &Change) -> Result<(), StoreError> {
    let payload = serde_json::to_string(change).map_err(|e| StoreError::Database(e.to_string()))?;
    sqlx::query("SELECT pg_notify($1, $2)").bind(CHANNEL).bind(payload).execute(&mut **tx).await.map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(())
}

/// The columns of every `machine_grants` read: (id, machine, account id, account name,
/// granted ms, by, revoked ms, revoked by, expires ms); the times are ms since the epoch.
type GrantQuery = (i64, String, i64, Option<String>, i64, Option<String>, Option<i64>, Option<String>, Option<i64>);

impl From<GrantQuery> for GrantRow {
    fn from((id, machine_id, account_id, account, granted_at_ms, granted_by, revoked_at_ms, revoked_by, expires_at_ms): GrantQuery) -> GrantRow {
        GrantRow { id, machine_id, account_id, account, granted_at_ms, granted_by, revoked_at_ms, revoked_by, expires_at_ms }
    }
}

/// Parse a NOTIFY payload of [`CHANNEL`].
pub fn parse_change(payload: &str) -> Option<Change> {
    serde_json::from_str(payload).ok()
}

/// The `LISTEN machine_grants` task: every notification of a grant change reaches `on_change`
/// (the Hub ends the live streams of a revoked pair). It ends when the connection is lost; the
/// next relayed request still reads the table, so a lost notification delays a change rather
/// than hiding it.
pub async fn listen(pool: PgPool, mut on_change: impl FnMut(&Change) + Send + 'static) {
    let mut listener = match PgListener::connect_with(&pool).await {
        Ok(listener) => listener,
        Err(e) => {
            log_warn!("postgres listen failed channel={CHANNEL} error={e}");
            return;
        }
    };
    if let Err(e) = listener.listen(CHANNEL).await {
        log_warn!("postgres listen failed channel={CHANNEL} error={e}");
        return;
    }
    log_info!("postgres listening channel={CHANNEL}");
    loop {
        match listener.recv().await {
            Ok(notification) => match parse_change(notification.payload()) {
                Some(change) => on_change(&change),
                None => log_warn!("postgres notification unparsable channel={CHANNEL} bytes={}", notification.payload().len()),
            },
            Err(e) => {
                log_warn!("postgres listen stream failed channel={CHANNEL} error={e}");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_ids_are_printable_and_bounded() {
        assert!(check_machine_id("lead-1").is_ok());
        assert!(check_machine_id("host.example:3084").is_ok());
        assert!(check_machine_id("").is_err());
        assert!(check_machine_id("two words").is_err());
        assert!(check_machine_id(&"a".repeat(257)).is_err());
    }

    #[test]
    fn a_lifetime_is_one_of_the_owner_s_choices_or_never() {
        assert_eq!(LIFETIME_DAYS, [7, 30, 90, 365]);
        assert_eq!(DEFAULT_DAYS, 90);
        assert_eq!(expires_after(Some(90), 1_700_000_000_000), Some(1_700_000_000_000 + 90 * 86_400_000));
        assert_eq!(expires_after(None, 1_700_000_000_000), None, "never");
        assert!(!is_expired(None, u64::MAX), "never is never past");
        assert!(!is_expired(Some(1_000), 999));
        assert!(is_expired(Some(1_000), 1_000), "past at the millisecond itself");
    }

    #[test]
    fn a_change_round_trips() {
        let change = Change { machine_id: "m1".to_owned(), account_id: 7, revoked: true, account_name: Some("liam".to_owned()), by: Some("hub-command".to_owned()) };
        let text = serde_json::to_string(&change).unwrap();
        assert_eq!(text, r#"{"machineId":"m1","accountId":7,"revoked":true,"accountName":"liam","by":"hub-command"}"#);
        assert_eq!(parse_change(&text), Some(change));
        // A payload of before the name rode along still parses.
        assert_eq!(parse_change(r#"{"machineId":"m1","accountId":7,"revoked":true}"#), Some(Change { machine_id: "m1".to_owned(), account_id: 7, revoked: true, account_name: None, by: None }));
        assert_eq!(parse_change("junk"), None);
    }
}
