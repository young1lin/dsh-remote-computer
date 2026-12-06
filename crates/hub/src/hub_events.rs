//! What the Hub command line tells a running Hub (2026-12-05, a finding of the independent
//! review: `account delete`, `account disable` and `account revoke-session` ran in their own
//! process and left the running Hub's streams, machine cookies and tunnels open until they
//! closed by themselves).
//!
//! The account store of a subcommand serves no Hub ([`crate::accounts::Accounts`] without
//! `end_sessions_through`), so in the transaction that ends sessions or removes machines it
//! NOTIFYs the channel [`CHANNEL`] with what ended; the running Hub listens ([`listen`]) and does
//! what it would have done itself ([`apply`]): the sessions' streams and machine cookies end, the
//! removed machines' tunnels close 1008 `machine_revoked`. A store attached to the running Hub
//! acts directly and sends nothing, so nothing happens twice. A shared machine's access that an
//! account deletion ended goes through the grant channel instead (`machine_grants`, whose
//! listener tells the gate `access-revoked`).
//!
//! A lost notification (the Hub was down, or its listener lost the connection) delays nothing
//! that matters for access: every request reads the session and grant tables anyway; only an
//! already open stream or tunnel stays until it closes.

use serde::{Deserialize, Serialize};
use sqlx::postgres::{PgListener, PgPool};
use sqlx::PgConnection;

use crate::hub::{Hub, CLOSE_SESSION_ENDED};
use crate::store::StoreError;
use crate::{log_info, log_warn, sessions, tunnel};

/// The PostgreSQL channel of these events.
pub const CHANNEL: &str = "hub_events";
/// Session hashes per notification: a NOTIFY payload must stay under 8000 bytes, and a hash is
/// 64 hex characters.
const SESSIONS_PER_EVENT: usize = 64;
/// Machine ids per notification (an id is at most 256 characters).
const MACHINES_PER_EVENT: usize = 16;

/// One event of [`CHANNEL`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Event {
    /// Sessions that ended (their token hashes, hex): their streams and machine cookies end.
    SessionsEnded { sessions: Vec<String> },
    /// Machines removed with an account: their tunnels close 1008 `machine_revoked`.
    MachinesRemoved { machines: Vec<String> },
}

/// NOTIFY that the sessions `hashes` ended, in as many notifications as the payload limit
/// needs; nothing for none. Inside the caller's transaction, so the Hub hears it on commit.
pub(crate) async fn sessions_ended(conn: &mut PgConnection, hashes: &[[u8; 32]]) -> Result<(), StoreError> {
    for chunk in hashes.chunks(SESSIONS_PER_EVENT) {
        notify(conn, &Event::SessionsEnded { sessions: chunk.iter().map(|hash| sessions::hex(hash)).collect() }).await?;
    }
    Ok(())
}

/// NOTIFY that the machines `ids` were removed; nothing for none.
pub(crate) async fn machines_removed(conn: &mut PgConnection, ids: &[String]) -> Result<(), StoreError> {
    for chunk in ids.chunks(MACHINES_PER_EVENT) {
        notify(conn, &Event::MachinesRemoved { machines: chunk.to_vec() }).await?;
    }
    Ok(())
}

async fn notify(conn: &mut PgConnection, event: &Event) -> Result<(), StoreError> {
    let payload = serde_json::to_string(event).map_err(|e| StoreError::Database(e.to_string()))?;
    sqlx::query("SELECT pg_notify($1, $2)").bind(CHANNEL).bind(payload).execute(conn).await.map(|_| ()).map_err(|e| StoreError::Database(e.to_string()))
}

/// Parse a payload of [`CHANNEL`].
pub fn parse(payload: &str) -> Option<Event> {
    serde_json::from_str(payload).ok()
}

/// What the running Hub does on an event: what an attached store would have done at once.
pub fn apply(hub: &Hub, event: &Event) {
    match event {
        Event::SessionsEnded { sessions } => {
            for hash in sessions.iter().filter_map(|hex| decode_hash(hex)) {
                let closed = hub.kick_session(&hash, CLOSE_SESSION_ENDED);
                log_info!("session ended by the command line token_hash_prefix={} streams={closed}", sessions::hex(&hash[..8]));
            }
        }
        Event::MachinesRemoved { machines } => {
            for machine in machines {
                let closed = hub.tunnels().forget_machine(machine).map(|gate| gate.try_send(tunnel::ToGate::Close { why: tunnel::CLOSE_MACHINE_REVOKED, reason: "machine-revoked" }).is_ok());
                log_info!("machine removed by the command line machine={machine} tunnel_closed={}", closed.unwrap_or(false));
            }
        }
    }
}

fn decode_hash(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// The `LISTEN hub_events` task: every event reaches `on_event`. It ends when the connection is
/// lost (logged), like the grant channel's listener.
pub async fn listen(pool: PgPool, mut on_event: impl FnMut(&Event) + Send + 'static) {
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
            Ok(notification) => match parse(notification.payload()) {
                Some(event) => on_event(&event),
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
    fn events_round_trip_and_stay_under_the_payload_limit() {
        let event = Event::SessionsEnded { sessions: vec!["ab".repeat(32); SESSIONS_PER_EVENT] };
        let text = serde_json::to_string(&event).unwrap();
        assert!(text.len() < 8000, "{} bytes", text.len());
        assert_eq!(parse(&text), Some(event));
        let event = Event::MachinesRemoved { machines: vec!["m".repeat(256); MACHINES_PER_EVENT] };
        let text = serde_json::to_string(&event).unwrap();
        assert!(text.len() < 8000, "{} bytes", text.len());
        assert_eq!(parse(&text), Some(event));
        assert!(text.starts_with(r#"{"t":"machines-removed""#));
        assert_eq!(parse("{}"), None);
    }

    #[test]
    fn a_session_hash_is_64_hex_characters() {
        assert_eq!(decode_hash(&"0f".repeat(32)), Some([0x0f; 32]));
        assert_eq!(decode_hash(&"0f".repeat(31)), None);
        assert_eq!(decode_hash(&"zz".repeat(32)), None);
    }
}
