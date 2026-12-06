//! The join ticket (2026-12-03, owner decision: one command with a pasted link instead of an
//! administrator's grant command): [`issue`] writes one for a signed-in account with two-step
//! sign-in on (`POST /api/v0/machines/join`), and a gate's hello that carries it takes it
//! (`tunnel::socket`) to register its device key as a machine, pending the account's
//! confirmation.
//!
//! Confirmation by matching code (owner decision of 2026-12-03 21:10: the server relays only
//! after the two sides were paired on the code): the take grants nothing. The ticket row keeps
//! the machine that took it (`machine_id`) and whether the account confirmed
//! (`confirmed_at_ms`); the account confirms within 15 minutes of the take ([`confirm`], with
//! the grant's lifetime), which writes the grant, or refuses ([`reject`]), which removes the
//! machine and its allowlist row. A machine may leave by itself ([`leave`]): the same removal.
//! The machine list shows a taken, unconfirmed machine as pending ([`pending_of_account`]).
//!
//! The ticket is 32 random bytes, base64url without padding (43 characters), lives 15 minutes
//! and is spent once; the table keeps its SHA-256 only, like a session. [`take`] is the one
//! use: the row is claimed by a conditional UPDATE (never `SELECT` then `UPDATE`), so two gates
//! presenting the same ticket at once get exactly one registration between them.
//!
//! The add-machine URL is `<origin>/add#ticket=<ticket>` (2026-12-05, owner decision:
//! `docs/implement/hub-admin-2026-12-05.md`). The ticket names the account; the Hub has no Rooms
//! (`docs/implement/hub-rooms-removed-2026-12-05.md`), so a machine is its device id and the
//! access the confirmation writes. A `room=` in a link of an earlier build is ignored by the
//! gates. The six-digit matching code both
//! sides show after the join binds the ticket and the device key that took it
//! ([`page_tunnel::match_code`], Q5 of the 2026-12-04 flow review): the Hub computes it from the
//! ticket hash it keeps and the key the take registered on the allowlist, the gate from the ticket
//! and its own key, and the person compares the two. Before a take there is no code, so the link
//! carries none; the issue answer names the join by [`join_id`] instead, which the machine list
//! repeats on the pending row the take made.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use sqlx::PgPool;

use crate::{allowlist, machine_grants, sessions, store::StoreError};

/// The rows of a pending join with the live allowlist key of the machine that took it (`NULL`
/// when the key is gone: such a join can be refused, never confirmed).
const PENDING_ROWS: &str = "SELECT t.ticket_hash, t.machine_id, t.used_at_ms, t.confirmed_at_ms, a.public_key FROM machine_join_tickets t LEFT JOIN device_allowlist a ON a.device_id = t.machine_id AND a.revoked_at IS NULL";

/// How long a join ticket may be taken after it was issued.
pub const LIFETIME_MS: u64 = 15 * 60_000;
/// The fragment route of the web page the URL opens (the page pastes the ticket into the gate's
/// command; the Hub never sees the ticket with a request other than the gate's hello).
pub const PAGE_FRAGMENT: &str = "add#ticket=";

/// The six digits of the join whose ticket hashes to `hash`, taken by the device key `key`
/// ([`page_tunnel::match_code`]).
pub fn match_code(hash: &[u8; 32], key: &[u8; 32]) -> String {
    page_tunnel::match_code(hash, key)
}

/// The matching code of a row: `None` without a 32-byte key.
fn code_of_row(hash: &[u8; 32], key: Option<&[u8]>) -> Option<String> {
    let key: [u8; 32] = key?.try_into().ok()?;
    Some(match_code(hash, &key))
}

/// The name of a join that its issue answer and its pending row share: the first 8 bytes of
/// the ticket hash in hex. Not a secret (the hash takes nothing); it lets the Add page find the
/// row its ticket made without the code, which only exists after the take.
pub fn join_id(hash: &[u8; 32]) -> String {
    hash[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A ticket as the issue route answers it (the page's URL is [`url`] with the public origin).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issued {
    /// The clear ticket, answered once and never stored.
    pub ticket: String,
    /// ms since the epoch.
    pub expires_at_ms: u64,
    /// [`join_id`] of the ticket.
    pub join_id: String,
}

/// What a taken ticket binds: the account, the name hint, and the matching code of the ticket
/// and the key that took it (there is no level: the owner's decision of 2026-12-03).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    pub account_id: i64,
    pub name_hint: Option<String>,
    pub match_code: String,
}

/// A ticket the account issued that a machine took and nobody confirmed yet (the machine
/// list shows it as pending).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub ticket_hash: [u8; 32],
    pub machine_id: String,
    /// ms since the epoch; the confirmation must come within [`LIFETIME_MS`] of it.
    pub taken_at_ms: i64,
    /// `None` when the machine's key is no longer on the allowlist (then only a refusal).
    pub match_code: Option<String>,
    /// [`join_id`] of the ticket.
    pub join_id: String,
}

/// What a confirmation wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmed {
    pub machine_id: String,
    pub expires_at_ms: Option<i64>,
}

/// Why a confirmation or a refusal did not happen.
#[derive(Debug)]
pub enum ConfirmError {
    /// No such ticket for this account (unknown, junk, or refused already).
    NotFound,
    /// No machine took the ticket yet.
    NotTaken,
    /// Confirmed before: the grant stands.
    Confirmed,
    /// Past the 15 minutes after the take.
    Expired,
    /// The code is not the one of the ticket and the key that took it, or that key is no
    /// longer on the allowlist. Names the machine that took the ticket, for the audit record.
    WrongCode { machine_id: String },
    Store(StoreError),
}

/// Why a ticket could not be taken; [`JoinError::reason`] is the text after `bad_join_ticket`.
#[derive(Debug)]
pub enum JoinError {
    /// Unknown, expired or used (one answer: a stranger with a guessed ticket learns nothing
    /// about which it is).
    Unusable,
    Store(StoreError),
}

impl JoinError {
    pub fn reason(&self) -> String {
        match self {
            JoinError::Unusable => "unknown, expired or used".to_owned(),
            JoinError::Store(e) => format!("the account store is unavailable ({e})"),
        }
    }
}

/// Whether `text` has the shape of a ticket (so a junk field never reaches the store).
pub fn looks_like_ticket(text: &str) -> bool {
    sessions::looks_like_cookie_value(text)
}

/// Issue a ticket for `account_id`, with an optional name hint (the machine's label
/// on the allowlist; the registry names it by its own `machine` frame). There is no level: the
/// owner's decision of 2026-12-03, the Hub forwards DSH and nothing more. Rows that expired more
/// than a day ago are dropped on the way.
pub async fn issue(pool: &PgPool, account_id: i64, name_hint: Option<&str>, now_ms: u64) -> Result<Issued, StoreError> {
    let db = |e: sqlx::Error| StoreError::Database(e.to_string());
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let ticket = URL_SAFE_NO_PAD.encode(bytes);
    let expires_at_ms = now_ms + LIFETIME_MS;
    sqlx::query("INSERT INTO machine_join_tickets (ticket_hash, account_id, name_hint, issued_at_ms, expires_at_ms) VALUES ($1, $2, $3, $4, $5)")
        .bind(sessions::token_hash(&ticket).as_slice())
        .bind(account_id)
        .bind(name_hint)
        .bind(now_ms as i64)
        .bind(expires_at_ms as i64)
        .execute(pool)
        .await
        .map_err(db)?;
    sqlx::query("DELETE FROM machine_join_tickets WHERE expires_at_ms < $1")
        .bind((now_ms.saturating_sub(86_400_000)) as i64)
        .execute(pool)
        .await
        .map_err(db)?;
    Ok(Issued { join_id: join_id(&sessions::token_hash(&ticket)), ticket, expires_at_ms })
}

/// The URL of the web page for `origin`: `<origin>/add#ticket=<ticket>`. It carries no matching
/// code (Q5 of the 2026-12-04 flow review): the code
/// depends on the device key that takes the ticket, and a code that travelled with the link would
/// match whoever took it.
pub fn url(origin: &str, ticket: &str) -> String {
    format!("{origin}/{PAGE_FRAGMENT}{ticket}")
}

/// A machine's join (the owner's decision of 2026-12-03 21:10): take the ticket `text` for the
/// machine `device_id` at `now_ms` - its one use, which records the machine on the row and grants
/// nothing yet - and register the hello's device key on the device allowlist (labelled by the
/// name hint, `added_by` the account whose ticket registered it, so a later
/// machine revoke can tell the registrar; `join` when that account is gone). The grant waits for
/// the confirmation ([`confirm`]). Called before the admission sees the hello, because closed
/// mode admits allowlisted keys only.
///
/// One transaction (R4 of the 2026-12-04 flow review): a store failure anywhere rolls the take
/// back with the rest, so the ticket stays usable and the gate, told to try again later, joins
/// with it once the store answers. The machine's lock ([`machine_grants::lock_machine`]) keeps
/// an account's deletion from deciding the machine is that account's alone meanwhile.
pub async fn join(pool: &PgPool, text: &str, device_id: &str, public_key: &[u8; 32], now_ms: u64) -> Result<Taken, JoinError> {
    if !looks_like_ticket(text) {
        return Err(JoinError::Unusable);
    }
    let store = |e: sqlx::Error| JoinError::Store(StoreError::Database(e.to_string()));
    let mut tx = pool.begin().await.map_err(store)?;
    machine_grants::lock_machine(&mut tx, device_id).await.map_err(JoinError::Store)?;
    let row: Option<(i64, Option<String>)> = sqlx::query_as(
        "UPDATE machine_join_tickets SET used_at_ms = $2, machine_id = $3 WHERE ticket_hash = $1 AND used_at_ms IS NULL AND expires_at_ms > $2 RETURNING account_id, name_hint",
    )
    .bind(sessions::token_hash(text).as_slice())
    .bind(now_ms as i64)
    .bind(device_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(store)?;
    let Some((account_id, name_hint)) = row else { return Err(JoinError::Unusable) };
    let by: Option<String> = sqlx::query_scalar("SELECT name FROM accounts WHERE id = $1").bind(account_id).fetch_optional(&mut *tx).await.map_err(store)?;
    allowlist::allow_in(&mut tx, device_id, public_key, name_hint.as_deref().unwrap_or(""), Some(by.as_deref().unwrap_or("join"))).await.map_err(JoinError::Store)?;
    tx.commit().await.map_err(store)?;
    Ok(Taken { account_id, name_hint, match_code: match_code(&sessions::token_hash(text), public_key) })
}

/// The tickets of the account that a machine took and nobody confirmed, by machine id: the
/// machine list shows each as pending with its matching code (from the machine's allowlist
/// key). One past the 15 minutes is still listed (the page offers a refusal then, not a
/// confirmation).
pub async fn pending_of_account(pool: &PgPool, account_id: i64) -> Result<Vec<Pending>, StoreError> {
    let rows: Vec<([u8; 32], Option<String>, i64, Option<i64>, Option<Vec<u8>>)> =
        sqlx::query_as(&format!("{PENDING_ROWS} WHERE t.account_id = $1 AND t.machine_id IS NOT NULL AND t.confirmed_at_ms IS NULL ORDER BY t.used_at_ms"))
            .bind(account_id)
            .fetch_all(pool)
            .await
            .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(rows
        .into_iter()
        .filter_map(|(ticket_hash, machine_id, taken_at_ms, _, key)| {
            Some(Pending { match_code: code_of_row(&ticket_hash, key.as_deref()), join_id: join_id(&ticket_hash), ticket_hash, machine_id: machine_id?, taken_at_ms })
        })
        .collect())
}

/// A join row: the ticket hash, the machine that took it, when it was taken and confirmed, and
/// the machine's live allowlist key.
type JoinRow = ([u8; 32], Option<String>, Option<i64>, Option<i64>, Option<Vec<u8>>);

/// Which pending join an account means: by the clear ticket (the Add page, which holds
/// it) or by the machine that took it (the machines list, which knows the hash only).
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    Ticket(&'a str),
    Machine(&'a str),
}

impl Target<'_> {
    fn valid(self) -> bool {
        match self {
            Target::Ticket(ticket) => looks_like_ticket(ticket),
            Target::Machine(id) => !id.is_empty() && id.len() <= machine_grants::MAX_MACHINE_ID_CHARS,
        }
    }

    /// The row of the account's pending join (the machine that took it, with the hash and the
    /// machine's live allowlist key the code derives from): by hash, or the newest pending one
    /// of the machine.
    async fn row(self, pool: &PgPool, account_id: i64) -> Result<Option<JoinRow>, ConfirmError> {
        let db = |e: sqlx::Error| ConfirmError::Store(StoreError::Database(e.to_string()));
        match self {
            Target::Ticket(ticket) => {
                sqlx::query_as(&format!("{PENDING_ROWS} WHERE t.ticket_hash = $1 AND t.account_id = $2"))
                    .bind(sessions::token_hash(ticket).as_slice())
                    .bind(account_id)
                    .fetch_optional(pool)
                    .await
                    .map_err(db)
            }
            Target::Machine(id) => {
                sqlx::query_as(&format!("{PENDING_ROWS} WHERE t.machine_id = $1 AND t.account_id = $2 AND t.confirmed_at_ms IS NULL ORDER BY t.used_at_ms DESC LIMIT 1"))
                    .bind(id)
                    .bind(account_id)
                    .fetch_optional(pool)
                    .await
                    .map_err(db)
            }
        }
    }
}

/// The account's pending join `target` confirmed with the code `code`: the access is written
/// (until `expires_at_ms`; `None` is never) and the row is marked, in one transaction. The order of the refusals is the contract's: unknown (or junk, or not
/// pending), not taken yet, confirmed before, past the 15 minutes, wrong code.
pub async fn confirm(pool: &PgPool, account_id: i64, target: Target<'_>, code: &str, expires_at_ms: Option<i64>, now_ms: u64) -> Result<Confirmed, ConfirmError> {
    let db = |e: sqlx::Error| ConfirmError::Store(StoreError::Database(e.to_string()));
    if !target.valid() {
        return Err(ConfirmError::NotFound);
    }
    let Some((hash, machine_id, taken_at_ms, confirmed_at_ms, key)) = target.row(pool, account_id).await? else { return Err(ConfirmError::NotFound) };
    let (Some(machine_id), Some(taken_at_ms)) = (machine_id, taken_at_ms) else { return Err(ConfirmError::NotTaken) };
    if confirmed_at_ms.is_some() {
        return Err(ConfirmError::Confirmed);
    }
    if (taken_at_ms as u64).saturating_add(LIFETIME_MS) <= now_ms {
        return Err(ConfirmError::Expired);
    }
    if code_of_row(&hash, key.as_deref()).as_deref() != Some(code) {
        return Err(ConfirmError::WrongCode { machine_id });
    }
    let mut tx = pool.begin().await.map_err(db)?;
    let marked = sqlx::query("UPDATE machine_join_tickets SET confirmed_at_ms = $3 WHERE ticket_hash = $1 AND account_id = $2 AND confirmed_at_ms IS NULL")
        .bind(hash.as_slice())
        .bind(account_id)
        .bind(now_ms as i64)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
    if marked == 0 {
        tx.rollback().await.map_err(db)?;
        return Err(ConfirmError::Confirmed);
    }
    machine_grants::grant_in(&mut tx, &machine_id, account_id, Some("join"), expires_at_ms).await.map_err(ConfirmError::Store)?;
    tx.commit().await.map_err(|e| ConfirmError::Store(StoreError::Database(e.to_string())))?;
    Ok(Confirmed { machine_id, expires_at_ms })
}

/// What a refusal removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    /// The machine that took the ticket, if one did.
    pub machine_id: Option<String>,
    pub allowlist_rows: u64,
    pub grant_rows: u64,
}

/// The account refuses its pending join `target`: the row goes (the link is dead), and the
/// machine that took it is removed - its allowlist row, its grants, its other ticket rows - so
/// it is gone as if it never joined (the owner's wording of 2026-12-03 21:10).
pub async fn reject(pool: &PgPool, account_id: i64, target: Target<'_>) -> Result<Removed, ConfirmError> {
    if !target.valid() {
        return Err(ConfirmError::NotFound);
    }
    let Some((hash, _, _, _, _)) = target.row(pool, account_id).await? else { return Err(ConfirmError::NotFound) };
    let row: Option<Option<String>> = sqlx::query_scalar("DELETE FROM machine_join_tickets WHERE ticket_hash = $1 AND account_id = $2 RETURNING machine_id")
        .bind(hash.as_slice())
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| ConfirmError::Store(StoreError::Database(e.to_string())))?;
    let Some(machine_id) = row else { return Err(ConfirmError::NotFound) };
    let mut removed = Removed { machine_id, allowlist_rows: 0, grant_rows: 0 };
    if let Some(machine_id) = removed.machine_id.clone() {
        let (allowlist_rows, grant_rows) = remove_machine_rows(pool, &machine_id).await.map_err(ConfirmError::Store)?;
        removed.allowlist_rows = allowlist_rows;
        removed.grant_rows = grant_rows;
    }
    Ok(removed)
}

/// The machine `machine_id` leaves: its allowlist row, its grants and its other ticket rows go.
/// Returns the counts.
pub async fn leave(pool: &PgPool, machine_id: &str) -> Result<Removed, StoreError> {
    let (allowlist_rows, grant_rows) = remove_machine_rows(pool, machine_id).await?;
    Ok(Removed { machine_id: Some(machine_id.to_owned()), allowlist_rows, grant_rows })
}

async fn remove_machine_rows(pool: &PgPool, machine_id: &str) -> Result<(u64, u64), StoreError> {
    let allowlist_rows = allowlist::delete(pool, machine_id).await?;
    sqlx::query("DELETE FROM machine_join_tickets WHERE machine_id = $1").bind(machine_id).execute(pool).await.map_err(|e| StoreError::Database(e.to_string()))?;
    let grant_rows = machine_grants::delete_machine(pool, machine_id).await?;
    Ok((allowlist_rows, grant_rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_has_the_shape_of_a_session_token_and_the_url_names_the_add_page() {
        assert!(looks_like_ticket(&URL_SAFE_NO_PAD.encode([7u8; 32])));
        for junk in ["", "abc", "not base64*", &"a".repeat(44)] {
            assert!(!looks_like_ticket(junk), "{junk:?}");
        }
        assert_eq!(url("http://127.0.0.1:50590", "abc"), "http://127.0.0.1:50590/add#ticket=abc", "no code in the link");
    }

    /// The Hub's code is the contract's: the shared vectors (computed with Node), from the hash
    /// the table keeps and the key the take registered.
    #[test]
    fn the_match_code_binds_the_ticket_hash_and_the_device_key() {
        let hash = sessions::token_hash(&"A".repeat(43));
        assert_eq!(match_code(&hash, &[0x11; 32]), "406480");
        assert_eq!(match_code(&hash, &[0x22; 32]), "868742", "another key, another code");
        assert_eq!(code_of_row(&hash, Some(&[0x11; 32][..])).as_deref(), Some("406480"));
        assert_eq!(code_of_row(&hash, None), None, "no live key, no code");
        assert_eq!(code_of_row(&hash, Some(&[0x11; 31][..])), None);
        assert_eq!(join_id(&hash), "0f007385b6f9d4b7");
    }
}
