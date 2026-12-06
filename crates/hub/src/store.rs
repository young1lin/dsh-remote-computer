//! PostgreSQL persistence of the Hub, enabled by `DRC_PG_URL` (environment or `.env`; see
//! `dotenv.rs`). Without it every `Store` is a no-op and the Hub stays in memory.
//!
//! What this module persists: the devices that said hello and the device keys the Hub pinned
//! through one writer task, in arrival order, in small batches; a full queue drops
//! the write and counts it rather than stalling the Hub (`GET /healthz` exposes the counters).
//! The account store (accounts, sessions, passkeys), the device allowlist and the machine
//! grants use the same pool through their own modules. The migration files of tables the Hub
//! no longer uses stay, so the checksums of a live database hold.
//!
//! Never logged: the URL, its password, frame contents.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sqlx::postgres::{PgPool, PgPoolOptions};
use tokio::sync::mpsc;

use crate::sessions;
use crate::{log_info, log_warn};

/// Writes waiting for the writer task; beyond this the write is dropped and counted.
pub const WRITE_QUEUE: usize = 1024;
/// Writes executed per round trip batch at most.
const WRITE_BATCH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceRow {
    pub device_id: String,
    pub name: String,
    pub role: String,
}

/// The key pinned for a device (`device_keys`): the Ed25519 verifying key of the first
/// authenticated hello of its device id (the Hub has no Rooms: a device id pins one key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKeyRow {
    pub device_id: String,
    /// The raw 32-byte Ed25519 verifying key.
    pub public_key: Vec<u8>,
    /// The client's label of the key at the time of pinning (a label, not the identity).
    pub key_id: String,
}

/// One write for the writer task.
#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    Device(DeviceRow),
    /// The device went offline: `last_seen_at`.
    DeviceSeen(String),
    /// A device key pinned; the row is never updated (`ON CONFLICT DO NOTHING`), so
    /// the first pinned key stays even when two Hub instances pin at the same moment.
    DeviceKey(DeviceKeyRow),
}

impl Write {
    pub fn kind(&self) -> &'static str {
        match self {
            Write::Device(_) => "device",
            Write::DeviceSeen(_) => "device_seen",
            Write::DeviceKey(_) => "device_key",
        }
    }
}

/// Counters for `GET /healthz`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct StoreStats {
    pub enabled: bool,
    pub queued: u64,
    pub written: u64,
    pub dropped: u64,
    pub failed: u64,
    /// Account session rows (expired or revoked) the retention sweep deleted.
    pub pruned_sessions: u64,
}

#[derive(Debug, Default)]
struct Counters {
    queued: AtomicU64,
    written: AtomicU64,
    dropped: AtomicU64,
    failed: AtomicU64,
    pruned_sessions: AtomicU64,
}

#[derive(Debug)]
pub enum StoreError {
    /// Connection or migration failure at start-up (the Hub refuses to start).
    Connect(String),
    Database(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Connect(m) => write!(f, "postgres connect: {m}"),
            StoreError::Database(m) => write!(f, "postgres: {m}"),
        }
    }
}

pub struct Store {
    pool: Option<PgPool>,
    tx: Option<mpsc::Sender<Write>>,
    counters: Arc<Counters>,
}

impl Default for Store {
    fn default() -> Self {
        Self::disabled()
    }
}

impl Store {
    /// The in-memory Hub: every method is a no-op.
    pub fn disabled() -> Self {
        Store { pool: None, tx: None, counters: Arc::default() }
    }

    pub fn enabled(&self) -> bool {
        self.pool.is_some()
    }

    /// The connection pool of a PostgreSQL-backed Hub (`None` when disabled): the account
    /// store, the allowlist and the machine grants use the same pool as the writer.
    pub fn pool(&self) -> Option<&PgPool> {
        self.pool.as_ref()
    }

    /// Connect, apply `migrations/` and start the writer task.
    pub async fn connect(url: &str) -> Result<Self, StoreError> {
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await
            .map_err(|e| StoreError::Connect(redact(&e.to_string(), url)))?;
        sqlx::migrate!("./migrations").run(&pool).await.map_err(|e| StoreError::Connect(e.to_string()))?;
        let (tx, rx) = mpsc::channel(WRITE_QUEUE);
        let counters = Arc::new(Counters::default());
        tokio::spawn(writer(pool.clone(), rx, counters.clone()));
        Ok(Store { pool: Some(pool), tx: Some(tx), counters })
    }

    pub fn stats(&self) -> StoreStats {
        let c = &self.counters;
        StoreStats {
            enabled: self.enabled(),
            queued: c.queued.load(Ordering::Relaxed),
            written: c.written.load(Ordering::Relaxed),
            dropped: c.dropped.load(Ordering::Relaxed),
            failed: c.failed.load(Ordering::Relaxed),
            pruned_sessions: c.pruned_sessions.load(Ordering::Relaxed),
        }
    }

    /// Queue a write; `false` when the store is disabled or the queue is full (counted).
    pub fn enqueue(&self, write: Write) -> bool {
        let Some(tx) = &self.tx else {
            return false;
        };
        match tx.try_send(write) {
            Ok(()) => {
                self.counters.queued.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.counters.dropped.fetch_add(1, Ordering::Relaxed);
                log_warn!("postgres write queue full; a write was dropped");
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    /// Wait until the writer has handled everything queued so far (tests, shutdown).
    pub async fn flush(&self) {
        let target = self.counters.queued.load(Ordering::Relaxed);
        for _ in 0..1000 {
            let done = self.counters.written.load(Ordering::Relaxed) + self.counters.failed.load(Ordering::Relaxed);
            if done >= target {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Every pinned device key, for the Hub table at start-up (a restarted Hub keeps
    /// refusing a changed key). Empty without PostgreSQL: pins then live in memory only.
    pub async fn device_keys(&self) -> Result<Vec<DeviceKeyRow>, StoreError> {
        let Some(pool) = &self.pool else {
            return Ok(Vec::new());
        };
        let rows: Vec<(String, Vec<u8>, String)> = sqlx::query_as("SELECT device_id, public_key, key_id FROM device_keys ORDER BY device_id")
            .fetch_all(pool)
            .await
            .map_err(|e| StoreError::Database(e.to_string()))?;
        Ok(rows.into_iter().map(|(device_id, public_key, key_id)| DeviceKeyRow { device_id, public_key, key_id }).collect())
    }

    /// The retention sweep of the account sessions, every ten minutes: rows dead
    /// (expired or revoked) for longer than the retention are deleted (`sessions::prune`).
    /// Returns the number deleted; `None` without PostgreSQL.
    pub async fn prune_sessions(&self, retention_days: i32) -> Option<u64> {
        self.pool.as_ref()?;
        let retention_ms = u64::from(retention_days.max(1) as u64) * 24 * 60 * 60 * 1000;
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        match sessions::prune(self.pool.as_ref()?, now_ms.saturating_sub(retention_ms)).await {
            Ok(deleted) => {
                self.counters.pruned_sessions.fetch_add(deleted, Ordering::Relaxed);
                log_info!("session retention sweep deleted={deleted}");
                Some(deleted)
            }
            Err(e) => {
                log_warn!("session retention sweep failed error={e}");
                None
            }
        }
    }
}

/// Replace the password of `url` in `text` (defence in depth: sqlx errors never
/// contain the URL, but a misconfigured `pg_hba` message might echo parts of it).
fn redact(text: &str, url: &str) -> String {
    let mut redacted = text.to_owned();
    if let Some((_, rest)) = url.split_once("://") {
        if let Some((userinfo, _)) = rest.split_once('@') {
            if let Some((_, password)) = userinfo.rsplit_once(':') {
                if !password.is_empty() {
                    redacted = redacted.replace(password, "***");
                }
            }
        }
    }
    redacted
}

/// The host and database of a URL for logs, without credentials: `127.0.0.1:5433/drc`.
pub fn describe(url: &str) -> String {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    after_scheme.rsplit_once('@').map(|(_, rest)| rest).unwrap_or(after_scheme).to_owned()
}

async fn writer(pool: PgPool, mut rx: mpsc::Receiver<Write>, counters: Arc<Counters>) {
    while let Some(first) = rx.recv().await {
        let mut batch = vec![first];
        while batch.len() < WRITE_BATCH {
            match rx.try_recv() {
                Ok(write) => batch.push(write),
                Err(_) => break,
            }
        }
        for write in batch {
            match apply(&pool, &write).await {
                Ok(()) => {
                    counters.written.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => {
                    counters.failed.fetch_add(1, Ordering::Relaxed);
                    log_warn!("postgres write failed kind={} error={}", write.kind(), e);
                }
            }
        }
    }
}

async fn apply(pool: &PgPool, write: &Write) -> Result<(), StoreError> {
    let db = |e: sqlx::Error| StoreError::Database(e.to_string());
    match write {
        Write::Device(d) => {
            sqlx::query(
                "INSERT INTO devices (device_id, name, role, last_seen_at) VALUES ($1, $2, $3, now()) \
                 ON CONFLICT (device_id) DO UPDATE SET name = EXCLUDED.name, role = EXCLUDED.role, last_seen_at = now()",
            )
            .bind(&d.device_id)
            .bind(&d.name)
            .bind(&d.role)
            .execute(pool)
            .await
            .map_err(db)?;
        }
        Write::DeviceSeen(device_id) => {
            sqlx::query("UPDATE devices SET last_seen_at = now() WHERE device_id = $1")
                .bind(device_id)
                .execute(pool)
                .await
                .map_err(db)?;
        }
        Write::DeviceKey(k) => {
            // The first pinned key of a device id wins, in this instance and across instances.
            sqlx::query(
                "INSERT INTO device_keys (device_id, public_key, key_id) VALUES ($1, $2, $3) \
                 ON CONFLICT (device_id) DO NOTHING",
            )
                .bind(&k.device_id)
                .bind(&k.public_key)
                .bind(&k.key_id)
                .execute(pool)
                .await
                .map_err(db)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_never_shows_credentials() {
        assert_eq!(describe("postgres://drc:secret@127.0.0.1:5433/drc"), "127.0.0.1:5433/drc");
        assert_eq!(describe("postgresql://h/db"), "h/db");
        assert_eq!(
            redact("login failed for drc:secret at 127.0.0.1", "postgres://drc:secret@127.0.0.1:5433/drc"),
            "login failed for drc:*** at 127.0.0.1"
        );
    }

    #[tokio::test]
    async fn a_disabled_store_is_a_no_op() {
        let store = Store::disabled();
        assert!(!store.enabled());
        assert!(!store.enqueue(Write::DeviceSeen("d".into())));
        assert!(store.device_keys().await.unwrap().is_empty());
        assert_eq!(store.prune_sessions(30).await, None);
        assert_eq!(store.stats(), StoreStats::default());
    }

    #[test]
    fn every_write_names_its_kind() {
        assert_eq!(Write::Device(DeviceRow { device_id: "d".into(), name: "n".into(), role: "host".into() }).kind(), "device");
        assert_eq!(Write::DeviceSeen("d".into()).kind(), "device_seen");
        assert_eq!(Write::DeviceKey(DeviceKeyRow { device_id: "d".into(), public_key: vec![1; 32], key_id: "k".into() }).kind(), "device_key");
    }
}
