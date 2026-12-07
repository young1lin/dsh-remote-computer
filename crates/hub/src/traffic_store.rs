//! The persisted traffic totals (`traffic` table, `migrations/0004_traffic.sql`,
//! `docs/designs/hub-traffic-2026-12-07.md`). The in-memory registry (`crate::traffic`) accumulates
//! per-account x machine byte counters; a background task drains deltas and upserts them here
//! (adding to the stored totals), and on start the registry seeds from these rows so cumulative
//! totals continue across a Hub restart.

use sqlx::postgres::PgPool;

use crate::store::StoreError;
use crate::traffic::{TrafficDelta, TrafficRow};

/// Add each delta to the stored totals of its pair (one batched upsert). The counters are
/// cumulative; the delta is the bytes since the last flush, so the stored column grows by it.
pub async fn upsert_deltas(pool: &PgPool, deltas: &[TrafficDelta], now_ms: u64) -> Result<(), StoreError> {
    if deltas.is_empty() {
        return Ok(());
    }
    let mut qb = sqlx::QueryBuilder::new(
        "INSERT INTO traffic (account_id, machine_id, browser_wire_in, browser_wire_out, browser_orig_in, browser_orig_out, tunnel_in, tunnel_out, updated_at_ms) ",
    );
    qb.push_values(deltas, |mut b, d| {
        b.push_bind(d.account_id)
            .push_bind(d.machine_id.clone())
            .push_bind(d.add[0] as i64)
            .push_bind(d.add[1] as i64)
            .push_bind(d.add[2] as i64)
            .push_bind(d.add[3] as i64)
            .push_bind(d.add[4] as i64)
            .push_bind(d.add[5] as i64)
            .push_bind(now_ms as i64);
    });
    qb.push(
        " ON CONFLICT (account_id, machine_id) DO UPDATE SET \
         browser_wire_in = traffic.browser_wire_in + EXCLUDED.browser_wire_in, \
         browser_wire_out = traffic.browser_wire_out + EXCLUDED.browser_wire_out, \
         browser_orig_in = traffic.browser_orig_in + EXCLUDED.browser_orig_in, \
         browser_orig_out = traffic.browser_orig_out + EXCLUDED.browser_orig_out, \
         tunnel_in = traffic.tunnel_in + EXCLUDED.tunnel_in, \
         tunnel_out = traffic.tunnel_out + EXCLUDED.tunnel_out, \
         updated_at_ms = EXCLUDED.updated_at_ms",
    );
    qb.build().execute(pool).await.map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(())
}

/// Every stored row, to seed the registry on start (the cumulative totals continue).
pub async fn load_all(pool: &PgPool) -> Result<Vec<TrafficRow>, StoreError> {
    let rows = sqlx::query_as::<_, (i64, String, i64, i64, i64, i64, i64, i64)>(
        "SELECT account_id, machine_id, browser_wire_in, browser_wire_out, browser_orig_in, browser_orig_out, tunnel_in, tunnel_out FROM traffic",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(rows
        .into_iter()
        .map(|(account_id, machine_id, a, b, c, d, e, f)| TrafficRow { account_id, machine_id, values: [a as u64, b as u64, c as u64, d as u64, e as u64, f as u64] })
        .collect())
}