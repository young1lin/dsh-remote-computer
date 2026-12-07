//! The persisted machine name (`machines` table, `migrations/0003_machines.sql`,
//! `docs/designs/hub-machine-name-2026-12-07.md`). A gate announces its name in the `machine`
//! frame; the Hub upserts it here on register so the name survives a Hub restart and shows for
//! an offline machine, instead of falling back to the raw machine id. One row per machine: a
//! device id is one machine, shared by every account granted on it. The plugin page owns the
//! name (its `machine.json`); the Hub mirrors the announced name, it does not rename.

use std::collections::HashMap;

use sqlx::postgres::PgPool;

use crate::store::StoreError;

/// Upsert the name a gate announced. Best-effort: the caller logs a failure and the register
/// still succeeds (the in-memory registry holds the name for this Hub's lifetime).
pub async fn remember_name(pool: &PgPool, machine_id: &str, name: &str, now_ms: u64) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO machines (machine_id, name, first_seen_at_ms, last_seen_at_ms) VALUES ($1, $2, $3, $3) \
         ON CONFLICT (machine_id) DO UPDATE SET name = EXCLUDED.name, last_seen_at_ms = EXCLUDED.last_seen_at_ms",
    )
    .bind(machine_id)
    .bind(name)
    .bind(now_ms as i64)
    .execute(pool)
    .await
    .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(())
}

/// Every persisted name, by machine id: `machines()` shows it for a machine the in-memory
/// registry does not hold (offline, or a Hub that just restarted).
pub async fn names(pool: &PgPool) -> Result<HashMap<String, String>, StoreError> {
    let rows = sqlx::query_as::<_, (String, String)>("SELECT machine_id, name FROM machines")
        .fetch_all(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(rows.into_iter().collect())
}