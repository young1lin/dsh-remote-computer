//! The Hub's audit trail (owner decisions of 2026-12-05, `docs/implement/hub-audit-2026-12-06.md`):
//! an append-only record of the invitations, the changes to accounts, the sign-ins, the pairing
//! of machines and their accesses, and the connections (a machine online or offline, a machine
//! page opened), in the table `audit_events` (`migrations/0001_init.sql`).
//!
//! Who reads what: an administrator reads every record (the Activity page); an account reads the
//! records it did or that are about it, and the online and offline records of the machines it
//! holds an access to, on its own sign-in security page. A member sees an address only where it
//! acted itself or where someone who was not signed in tried its account.
//!
//! A record is written after the action it records succeeded, from the place that knows who
//! acted and from which address (a route, the tunnel, the command line). A write that fails is
//! logged and counted, and the action stands: the trail never decides whether something may
//! happen. Never written: a ticket, a token, a cookie, a password, a code, an invitation URL, and
//! the name typed for an account that does not exist (it may be a password typed in the wrong
//! field).

use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::log_warn;

/// How long a record is kept when `DRC_AUDIT_RETENTION_DAYS` is unset (the owner's year).
pub const DEFAULT_RETENTION_DAYS: i64 = 365;
/// Records per page unless the request asks for fewer.
pub const PAGE_DEFAULT: i64 = 50;
/// The most records one page answers.
pub const PAGE_MAX: i64 = 200;
/// How far back the expiry sweep looks for an access that ended unrecorded (a Hub that was
/// down when it ended records it once it runs again).
const EXPIRY_LOOKBACK_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Writes that failed since the process started (`GET /healthz`).
static FAILED: AtomicU64 = AtomicU64::new(0);

/// The failed writes so far.
pub fn failed_writes() -> u64 {
    FAILED.load(Ordering::Relaxed)
}

/// The kinds of record. They are stored and answered as these strings: a new kind is added, an
/// existing one keeps its meaning.
pub mod kind {
    pub const INVITATION_ISSUED: &str = "invitation.issued";
    /// The invitation was used: a passkey registered, or the password set at the link (the
    /// detail's `method` says which).
    pub const INVITATION_USED: &str = "invitation.used";

    pub const ACCOUNT_CREATED: &str = "account.created";
    pub const ACCOUNT_DELETED: &str = "account.deleted";
    pub const ACCOUNT_DISABLED: &str = "account.disabled";
    pub const ACCOUNT_ENABLED: &str = "account.enabled";
    pub const ACCOUNT_ADMIN: &str = "account.admin";
    pub const ACCOUNT_PASSWORD: &str = "account.password_changed";
    pub const ACCOUNT_SECOND_FACTOR_RESET: &str = "account.second_factor_reset";
    pub const TOTP_ENABLED: &str = "totp.enabled";
    pub const TOTP_DISABLED: &str = "totp.disabled";
    /// An account removed one of its passkeys (2026-12-06); the record names the passkey.
    pub const PASSKEY_REMOVED: &str = "passkey.removed";

    pub const SIGN_IN_OK: &str = "sign_in.ok";
    pub const SIGN_IN_REFUSED: &str = "sign_in.refused";
    pub const SIGN_OUT: &str = "sign_out";
    /// An account ended another of its own live sessions from the Sessions card (2026-12-16);
    /// the detail names the session by the prefix of its token hash.
    pub const SESSION_REVOKED: &str = "session.revoked";

    /// An add-machine link was issued.
    pub const MACHINE_LINK_ISSUED: &str = "machine.link_issued";
    /// A machine used the link: it waits for the matching code.
    pub const MACHINE_JOINED: &str = "machine.joined";
    /// The account confirmed the matching code: the access starts.
    pub const MACHINE_CONFIRMED: &str = "machine.confirmed";
    pub const MACHINE_REJECTED: &str = "machine.rejected";
    /// The command line put a machine on the allowlist or granted an access.
    pub const MACHINE_ALLOWED: &str = "machine.allowed";
    pub const ACCESS_GRANTED: &str = "machine.access_granted";
    pub const ACCESS_RENEWED: &str = "machine.access_renewed";
    pub const ACCESS_REVOKED: &str = "machine.access_revoked";
    pub const ACCESS_EXPIRED: &str = "machine.access_expired";
    pub const MACHINE_REMOVED: &str = "machine.removed";
    /// The machine left the Hub from its own page.
    pub const MACHINE_LEFT: &str = "machine.left";

    pub const MACHINE_ONLINE: &str = "machine.online";
    pub const MACHINE_OFFLINE: &str = "machine.offline";
    pub const PAGE_OPENED: &str = "machine.page_opened";
}

/// The groups the Activity page filters by, in the owner's words: invitations, account changes,
/// pairing (matching) and connections.
pub fn group_kinds(group: &str) -> Option<&'static [&'static str]> {
    use kind::*;
    Some(match group {
        "invitations" => &[INVITATION_ISSUED, INVITATION_USED],
        "accounts" => &[ACCOUNT_CREATED, ACCOUNT_DELETED, ACCOUNT_DISABLED, ACCOUNT_ENABLED, ACCOUNT_ADMIN, ACCOUNT_PASSWORD, ACCOUNT_SECOND_FACTOR_RESET, TOTP_ENABLED, TOTP_DISABLED],
        "pairing" => &[MACHINE_LINK_ISSUED, MACHINE_JOINED, MACHINE_CONFIRMED, MACHINE_REJECTED, MACHINE_ALLOWED, ACCESS_GRANTED, ACCESS_RENEWED, ACCESS_REVOKED, ACCESS_EXPIRED, MACHINE_REMOVED, MACHINE_LEFT],
        "connections" => &[SIGN_IN_OK, SIGN_IN_REFUSED, SIGN_OUT, MACHINE_ONLINE, MACHINE_OFFLINE, PAGE_OPENED],
        _ => return None,
    })
}

/// Who did it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    /// A signed-in account (or the person holding its invitation).
    Account(i64),
    /// `dsh-remote-hub account|machine|device ...` on the Hub's host.
    CommandLine,
    /// A machine's gate, through its tunnel.
    Machine(String),
    /// The Hub itself: an expiry it noticed.
    Hub,
    /// Someone not signed in: a refused sign-in.
    Visitor,
}

impl Actor {
    fn kind(&self) -> &'static str {
        match self {
            Actor::Account(_) => "account",
            Actor::CommandLine => "command_line",
            Actor::Machine(_) => "machine",
            Actor::Hub => "hub",
            Actor::Visitor => "visitor",
        }
    }
}

/// One record to write.
#[derive(Debug, Clone)]
pub struct Event {
    kind: &'static str,
    actor: Actor,
    subject: Option<i64>,
    subject_name: Option<String>,
    machine: Option<String>,
    machine_label: Option<String>,
    ip: Option<IpAddr>,
    detail: Value,
}

impl Event {
    pub fn new(kind: &'static str, actor: Actor) -> Self {
        let machine = match &actor {
            Actor::Machine(id) => Some(id.clone()),
            _ => None,
        };
        Event { kind, actor, subject: None, subject_name: None, machine, machine_label: None, ip: None, detail: Value::Object(Default::default()) }
    }

    /// The account the record is about; its name is read when the record is written.
    pub fn subject(mut self, account_id: i64) -> Self {
        self.subject = Some(account_id);
        self
    }

    /// The account the record is about, named: for an account whose row is gone (a deletion) or
    /// not known by its id.
    pub fn subject_named(mut self, account_id: Option<i64>, name: &str) -> Self {
        self.subject = account_id;
        self.subject_name = Some(name.to_owned());
        self
    }

    /// The machine; its label is read from the allowlist when the record is written.
    pub fn machine(mut self, machine_id: &str) -> Self {
        self.machine = Some(machine_id.to_owned());
        self
    }

    /// The machine with the label it had, for a machine whose allowlist row is gone.
    pub fn machine_labelled(mut self, machine_id: &str, label: Option<&str>) -> Self {
        self.machine = Some(machine_id.to_owned());
        self.machine_label = label.map(str::to_owned).filter(|label| !label.is_empty());
        self
    }

    /// The name the machine announced on its tunnel, the one the machine list shows: it goes
    /// before the label given when the machine was added, so a machine has one name in every
    /// record. `None` or an empty name keeps the label.
    pub fn announced_name(mut self, name: Option<String>) -> Self {
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            self.machine_label = Some(name);
        }
        self
    }

    pub fn ip(mut self, ip: IpAddr) -> Self {
        self.ip = Some(ip);
        self
    }

    pub fn detail(mut self, detail: Value) -> Self {
        self.detail = detail;
        self
    }

    pub fn kind(&self) -> &'static str {
        self.kind
    }
}

/// The bus activity envelope of one record for a recipient account (the push and the snapshot
/// share it): an explicit field whitelist (id, kind, atMs, actorKind, machineId, machineLabel,
/// ip, detail) with the SAME IP mask as list_own - the address shows only where the recipient
/// acted itself or a visitor tried it. The account ids and names are redundant for an
/// own-scoped feed (the actor or the subject is always the recipient) and stay out.
pub fn activity_envelope(record: &Record, recipient_account_id: i64) -> Value {
    let ip_visible = record.actor_kind == "visitor" || record.actor_account_id == Some(recipient_account_id);
    let mut envelope = json!({
        "t": "activity.record",
        "id": record.id,
        "kind": record.kind,
        "atMs": record.at_ms,
        "actorKind": record.actor_kind,
        "detail": record.detail,
    });
    if let Some(machine) = &record.machine_id {
        envelope["machineId"] = json!(machine);
    }
    if let Some(label) = &record.machine_label {
        envelope["machineLabel"] = json!(label);
    }
    if ip_visible {
        if let Some(ip) = &record.ip {
            envelope["ip"] = json!(ip);
        }
    }
    envelope
}

/// The event with its machine named as the running Hub knows it (see [`Event::announced_name`]).
/// The command line runs outside the Hub, so its records keep the allowlist label.
pub fn named_by(hub: &crate::hub::Hub, event: Event) -> Event {
    let announced = event.machine.as_deref().and_then(|id| hub.tunnels().machine(id)).map(|info| info.name);
    event.announced_name(announced)
}

/// Write one record at `at_ms`. A failure is logged with the kind and counted, never raised:
/// the action it records already happened.
pub async fn record(pool: &PgPool, at_ms: u64, event: Event, bus: Option<&crate::bus::Bus>) -> bool {
    let actor_account = match &event.actor {
        Actor::Account(id) => Some(*id),
        _ => None,
    };
    let written = sqlx::query_as::<_, (i64, Option<String>, Option<String>)>(
        "INSERT INTO audit_events (at, kind, actor_kind, actor_account_id, actor_name, subject_account_id, subject_name, machine_id, machine_label, ip, detail) \
         VALUES (to_timestamp($1::double precision / 1000.0), $2, $3, $4, (SELECT name FROM accounts WHERE id = $4), \
                 $5, COALESCE($6, (SELECT name FROM accounts WHERE id = $5)), \
                 $7, COALESCE($8, (SELECT NULLIF(label, '') FROM device_allowlist WHERE device_id = $7 AND revoked_at IS NULL ORDER BY id DESC LIMIT 1)), \
                 $9, $10) \
         RETURNING id, machine_label, ip",
    )
    .bind(at_ms as i64)
    .bind(event.kind)
    .bind(event.actor.kind())
    .bind(actor_account)
    .bind(event.subject)
    .bind(event.subject_name.as_deref())
    .bind(event.machine.as_deref())
    .bind(event.machine_label.as_deref())
    .bind(event.ip.map(|ip| ip.to_string()))
    .bind(&event.detail)
    .fetch_one(pool)
    .await;
    let (id, machine_label, ip) = match written {
        Ok(row) => row,
        Err(e) => {
            FAILED.fetch_add(1, Ordering::Relaxed);
            log_warn!("audit write failed kind={} error=\"{e}\"", event.kind);
            return false;
        }
    };
    // The best-effort push (docs/designs/hub-event-bus-2026-12-07.md, section 6): the in-process
    // record hook taps the bus. The command line passes no bus (its records appear on resync).
    if let Some(bus) = bus {
        let record = Record {
            id,
            at_ms: at_ms as i64,
            kind: event.kind.to_owned(),
            actor_kind: event.actor.kind().to_owned(),
            actor_account_id: actor_account,
            actor_name: None,
            subject_account_id: event.subject,
            subject_name: None,
            machine_id: event.machine.clone(),
            machine_label,
            ip,
            detail: event.detail.clone(),
        };
        push_activity(pool, bus, &record).await;
    }
    true
}

/// Push one record to the accounts whose own-activity feed carries it: the list_own predicate
/// (actor=self OR subject=self OR an online/offline record of a machine they hold) MINUS the
/// actor-self/subject-other records (those name another account - every admin action - and stay
/// pull). The IP is masked per recipient by activity_envelope (the list_own CASE). A renewal is
/// not pushed (no NOTIFY): it appears on the next REST resync, a disclosed best-effort boundary.
async fn push_activity(pool: &PgPool, bus: &crate::bus::Bus, record: &Record) {
    if record.kind == kind::ACCESS_RENEWED {
        return;
    }
    let mut recipients: Vec<i64> = Vec::new();
    // The actor, unless the record names another account as its subject (an admin action).
    if let Some(actor) = record.actor_account_id {
        if record.subject_account_id.map_or(true, |subject| subject == actor) {
            recipients.push(actor);
        }
    }
    // The subject, when the actor is someone else: subject-self arrives.
    if let Some(subject) = record.subject_account_id {
        if record.actor_account_id != Some(subject) {
            recipients.push(subject);
        }
    }
    // The holders of the machine for an online/offline record (a gate's own IP never reaches them).
    if record.kind == kind::MACHINE_ONLINE || record.kind == kind::MACHINE_OFFLINE {
        if let Some(machine) = &record.machine_id {
            let holders: Vec<i64> = sqlx::query_scalar("SELECT account_id FROM machine_grants WHERE machine_id = $1 AND revoked_at IS NULL")
                .bind(machine)
                .fetch_all(pool)
                .await
                .unwrap_or_default();
            recipients.extend(holders);
        }
    }
    recipients.sort_unstable();
    recipients.dedup();
    for recipient in recipients {
        bus.publish_text(recipient, activity_envelope(record, recipient));
    }
}

/// The live label of a machine on the allowlist, read before a removal deletes it.
pub async fn machine_label(pool: &PgPool, machine_id: &str) -> Option<String> {
    sqlx::query_scalar::<_, String>("SELECT label FROM device_allowlist WHERE device_id = $1 AND revoked_at IS NULL ORDER BY id DESC LIMIT 1")
        .bind(machine_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .filter(|label| !label.is_empty())
}

/// One record as the API answers it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: i64,
    pub at_ms: i64,
    pub kind: String,
    /// `account`, `command_line`, `machine`, `hub` or `visitor`.
    pub actor_kind: String,
    pub actor_account_id: Option<i64>,
    pub actor_name: Option<String>,
    pub subject_account_id: Option<i64>,
    pub subject_name: Option<String>,
    pub machine_id: Option<String>,
    pub machine_label: Option<String>,
    pub ip: Option<String>,
    pub detail: Value,
}

type RecordRow = (i64, i64, String, String, Option<i64>, Option<String>, Option<i64>, Option<String>, Option<String>, Option<String>, Option<String>, Value);

impl Record {
    fn from_row((id, at_ms, kind, actor_kind, actor_account_id, actor_name, subject_account_id, subject_name, machine_id, machine_label, ip, detail): RecordRow) -> Self {
        Record { id, at_ms, kind, actor_kind, actor_account_id, actor_name, subject_account_id, subject_name, machine_id, machine_label, ip, detail }
    }
}

/// A page of records, newest first, and the cursor of the next (older) page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    pub events: Vec<Record>,
    /// The `before` of the next page; `None` on the last one.
    pub next: Option<i64>,
}

/// What an administrator's list is narrowed to.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Records the account did or that are about it.
    pub account: Option<i64>,
    pub machine: Option<String>,
    /// One of [`group_kinds`]'s groups.
    pub kinds: Option<&'static [&'static str]>,
    /// The id of the last record of the previous page.
    pub before: Option<i64>,
    pub limit: i64,
}

const COLUMNS: &str = "id, floor(extract(epoch FROM at) * 1000)::bigint, kind, actor_kind, actor_account_id, actor_name, subject_account_id, subject_name, machine_id, machine_label";
/// Newest first; a cursor is the last record's id, compared with its `(at, id)` so a record
/// written late with an earlier time (an expiry) still falls on one page only.
const AFTER_CURSOR: &str = "($1::bigint IS NULL OR (at, id) < (SELECT at, id FROM audit_events WHERE id = $1))";

fn page_of(mut rows: Vec<RecordRow>, limit: i64) -> Page {
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let events: Vec<Record> = rows.into_iter().map(Record::from_row).collect();
    let next = if more { events.last().map(|record| record.id) } else { None };
    Page { events, next }
}

/// Every record, for an administrator.
pub async fn list_all(pool: &PgPool, filter: &Filter) -> Result<Page, sqlx::Error> {
    let limit = filter.limit.clamp(1, PAGE_MAX);
    let kinds: Option<Vec<String>> = filter.kinds.map(|kinds| kinds.iter().map(|kind| (*kind).to_owned()).collect());
    let rows: Vec<RecordRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS}, ip, detail FROM audit_events \
         WHERE {AFTER_CURSOR} \
           AND ($2::bigint IS NULL OR actor_account_id = $2 OR subject_account_id = $2) \
           AND ($3::text IS NULL OR machine_id = $3) \
           AND ($4::text[] IS NULL OR kind = ANY($4)) \
         ORDER BY at DESC, id DESC LIMIT $5"
    ))
    .bind(filter.before)
    .bind(filter.account)
    .bind(filter.machine.as_deref())
    .bind(kinds)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    Ok(page_of(rows, limit))
}

/// The records of one account: those it did, those about it, and the online and offline records
/// of the machines it holds a live access to. The address shows where the account acted itself
/// or where a visitor tried it, and nowhere else.
pub async fn list_own(pool: &PgPool, account_id: i64, before: Option<i64>, limit: i64) -> Result<Page, sqlx::Error> {
    let limit = limit.clamp(1, PAGE_MAX);
    let rows: Vec<RecordRow> = sqlx::query_as(&format!(
        "SELECT {COLUMNS}, CASE WHEN actor_account_id = $2 OR actor_kind = 'visitor' THEN ip END, detail FROM audit_events \
         WHERE {AFTER_CURSOR} \
           AND (actor_account_id = $2 OR subject_account_id = $2 \
                OR (kind IN ('{online}', '{offline}') AND machine_id IN (SELECT machine_id FROM machine_grants WHERE account_id = $2 AND revoked_at IS NULL))) \
         ORDER BY at DESC, id DESC LIMIT $3",
        online = kind::MACHINE_ONLINE,
        offline = kind::MACHINE_OFFLINE,
    ))
    .bind(before)
    .bind(account_id)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    Ok(page_of(rows, limit))
}

/// Delete the records older than `retention_days` (0 or less keeps them all); the number deleted.
pub async fn prune(pool: &PgPool, retention_days: i64, now_ms: u64) -> Result<u64, sqlx::Error> {
    if retention_days <= 0 {
        return Ok(0);
    }
    let cutoff_ms = (now_ms as i64).saturating_sub(retention_days.saturating_mul(24 * 60 * 60 * 1000));
    Ok(sqlx::query("DELETE FROM audit_events WHERE at < to_timestamp($1::double precision / 1000.0)").bind(cutoff_ms).execute(pool).await?.rows_affected())
}

/// Record, once each, the accesses whose end passed in the last 30 days and that nobody revoked:
/// at the time they ended, by the Hub. A renewal moves the end, so a renewed access that ends
/// again is recorded again. The number written.
pub async fn record_expired_accesses(pool: &PgPool, now_ms: u64) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(&format!(
        "INSERT INTO audit_events (at, kind, actor_kind, subject_account_id, subject_name, machine_id, machine_label, detail, dedupe_key) \
         SELECT to_timestamp(g.expires_at_ms::double precision / 1000.0), '{kind}', 'hub', g.account_id, a.name, g.machine_id, \
                (SELECT NULLIF(d.label, '') FROM device_allowlist d WHERE d.device_id = g.machine_id AND d.revoked_at IS NULL ORDER BY d.id DESC LIMIT 1), \
                jsonb_build_object('expiresAtMs', g.expires_at_ms), \
                '{kind}:' || g.id || ':' || g.expires_at_ms \
         FROM machine_grants g JOIN accounts a ON a.id = g.account_id \
         WHERE g.revoked_at IS NULL AND g.expires_at_ms IS NOT NULL AND g.expires_at_ms <= $1 AND g.expires_at_ms > $1 - $2 \
         ON CONFLICT (dedupe_key) WHERE dedupe_key IS NOT NULL DO NOTHING",
        kind = kind::ACCESS_EXPIRED,
    ))
    .bind(now_ms as i64)
    .bind(EXPIRY_LOOKBACK_MS)
    .execute(pool)
    .await?
    .rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_is_in_one_group() {
        use kind::*;
        let every = [
            INVITATION_ISSUED, INVITATION_USED, ACCOUNT_CREATED, ACCOUNT_DELETED, ACCOUNT_DISABLED, ACCOUNT_ENABLED, ACCOUNT_ADMIN, ACCOUNT_PASSWORD, ACCOUNT_SECOND_FACTOR_RESET, TOTP_ENABLED, TOTP_DISABLED, SIGN_IN_OK, SIGN_IN_REFUSED, SIGN_OUT,
            MACHINE_LINK_ISSUED, MACHINE_JOINED, MACHINE_CONFIRMED, MACHINE_REJECTED, MACHINE_ALLOWED, ACCESS_GRANTED, ACCESS_RENEWED, ACCESS_REVOKED, ACCESS_EXPIRED, MACHINE_REMOVED, MACHINE_LEFT, MACHINE_ONLINE, MACHINE_OFFLINE, PAGE_OPENED,
        ];
        for kind in every {
            let groups = ["invitations", "accounts", "pairing", "connections"].into_iter().filter(|group| group_kinds(group).is_some_and(|kinds| kinds.contains(&kind))).count();
            assert_eq!(groups, 1, "{kind}");
        }
        assert!(group_kinds("everything").is_none());
    }

    #[test]
    fn a_machine_actor_names_its_machine() {
        let event = Event::new(kind::MACHINE_ONLINE, Actor::Machine("dsh-abc".into()));
        assert_eq!(event.machine.as_deref(), Some("dsh-abc"));
        assert_eq!(event.actor.kind(), "machine");
        let event = Event::new(kind::MACHINE_REMOVED, Actor::Account(7)).machine_labelled("dsh-abc", Some(""));
        assert_eq!((event.machine.as_deref(), event.machine_label), (Some("dsh-abc"), None), "an empty label is no label");
        // The announced name goes before the label; none, or an empty one, keeps the label.
        let labelled = || Event::new(kind::MACHINE_LEFT, Actor::Machine("dsh-abc".into())).machine_labelled("dsh-abc", Some("Lead's laptop"));
        assert_eq!(labelled().announced_name(Some("all-test".into())).machine_label.as_deref(), Some("all-test"));
        assert_eq!(labelled().announced_name(None).machine_label.as_deref(), Some("Lead's laptop"));
        assert_eq!(labelled().announced_name(Some(String::new())).machine_label.as_deref(), Some("Lead's laptop"));
    }
}
