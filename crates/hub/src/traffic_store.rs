//! The persisted traffic totals (the traffic table, migrations/0004_traffic.sql,
//! docs/designs/hub-traffic-2026-12-07.md) and the hourly buckets (traffic_buckets,
//! migrations/0005_traffic_buckets.sql, docs/designs/hub-event-bus-2026-12-07.md).
//! The in-memory registry (crate::traffic) accumulates per-account x machine byte counters;
//! a background task drains deltas and adds them to BOTH the stored cumulative totals and the
//! current hour bucket in ONE explicit transaction (flush_deltas), and on start the registry
//! seeds from the cumulative rows so totals continue across a Hub restart.
//!
//! Aggregation (aggregate) computes the local today/month sums and the 24h hourly / 30d
//! daily trend from the hourly rows, zero-filled, under a tzOffset of minutes EAST of UTC
//! (the negated JS getTimezoneOffset()). Exact for fixed whole-hour offsets; DST zones and
//! non-whole-hour offsets are approximate by at most one boundary hour/day (disclosed in the
//! design). Buckets are pruned at 90 days (prune_buckets); there is no history beyond that.

use serde::Serialize;
use sqlx::postgres::PgPool;

use crate::store::StoreError;
use crate::traffic::{TrafficDelta, TrafficRow};

/// One hour in ms: the bucket width (the design's hour attribution bound).
pub const HOUR_MS: u64 = 3_600_000;
/// One day in ms.
pub const DAY_MS: u64 = 86_400_000;
/// Hourly buckets are kept this many days; daily/monthly/trend are computed within the window.
pub const BUCKET_RETENTION_DAYS: u64 = 90;
/// The most minutes east of UTC a tzOffset may name (UTC+14).
pub const TZ_OFFSET_MAX: i64 = 840;
/// The least minutes east of UTC a tzOffset may name (UTC-12).
pub const TZ_OFFSET_MIN: i64 = -720;

/// The hour bucket a flush at now_ms attributes its deltas to: floor(now / 1h) * 1h.
pub fn hour_start(now_ms: u64) -> u64 {
    now_ms / HOUR_MS * HOUR_MS
}

/// Validate a tzOffset query value: minutes east of UTC, within the real-world range.
pub fn validate_tz_offset(minutes: i64) -> Result<i64, String> {
    if (TZ_OFFSET_MIN..=TZ_OFFSET_MAX).contains(&minutes) {
        Ok(minutes)
    } else {
        Err(format!("tzOffset must be between {TZ_OFFSET_MIN} and {TZ_OFFSET_MAX} minutes east of UTC"))
    }
}

/// The period a pull route summarizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Today,
    Month,
    All,
}

impl Period {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "today" => Some(Period::Today),
            "month" => Some(Period::Month),
            "all" => Some(Period::All),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Period::Today => "today",
            Period::Month => "month",
            Period::All => "all",
        }
    }
}

/// Add each delta to the stored totals of its pair (one batched upsert). The counters are
/// cumulative; the delta is the bytes since the last flush, so the stored column grows by it.
/// Kept for the cumulative-only path; the Hub's flush uses flush_deltas (both tables, one tx).
pub async fn upsert_deltas(pool: &PgPool, deltas: &[TrafficDelta], now_ms: u64) -> Result<(), StoreError> {
    if deltas.is_empty() {
        return Ok(());
    }
    let mut tx = pool.begin().await.map_err(db)?;
    upsert_totals_in(&mut tx, deltas, now_ms).await?;
    tx.commit().await.map_err(db)?;
    Ok(())
}

/// The Hub's 5s flush: add the deltas to BOTH the cumulative traffic totals and the current
/// hour bucket of traffic_buckets, in ONE explicit transaction, so a failure leaves neither
/// table half-written (the caller restores the deltas and the next tick retries them into the
/// recovery hour). Idle pairs write no rows (the drain omits zero deltas).
pub async fn flush_deltas(pool: &PgPool, deltas: &[TrafficDelta], now_ms: u64) -> Result<(), StoreError> {
    if deltas.is_empty() {
        return Ok(());
    }
    let mut tx = pool.begin().await.map_err(db)?;
    upsert_totals_in(&mut tx, deltas, now_ms).await?;
    upsert_buckets_in(&mut tx, deltas, hour_start(now_ms)).await?;
    tx.commit().await.map_err(db)?;
    Ok(())
}

fn db(e: sqlx::Error) -> StoreError {
    StoreError::Database(e.to_string())
}

/// The cumulative upsert inside the caller's transaction.
async fn upsert_totals_in(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, deltas: &[TrafficDelta], now_ms: u64) -> Result<(), StoreError> {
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
    qb.build().execute(&mut **tx).await.map_err(db)?;
    Ok(())
}

/// The hourly bucket upsert inside the caller's transaction: the same deltas added to the
/// bucket of hour_start_ms (the hour of the flush, the design's attribution bound).
async fn upsert_buckets_in(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, deltas: &[TrafficDelta], hour_start_ms: u64) -> Result<(), StoreError> {
    let mut qb = sqlx::QueryBuilder::new(
        "INSERT INTO traffic_buckets (account_id, machine_id, hour_start_ms, browser_wire_in, browser_wire_out, browser_orig_in, browser_orig_out, tunnel_in, tunnel_out) ",
    );
    qb.push_values(deltas, |mut b, d| {
        b.push_bind(d.account_id)
            .push_bind(d.machine_id.clone())
            .push_bind(hour_start_ms as i64)
            .push_bind(d.add[0] as i64)
            .push_bind(d.add[1] as i64)
            .push_bind(d.add[2] as i64)
            .push_bind(d.add[3] as i64)
            .push_bind(d.add[4] as i64)
            .push_bind(d.add[5] as i64);
    });
    qb.push(
        " ON CONFLICT (account_id, machine_id, hour_start_ms) DO UPDATE SET \
         browser_wire_in = traffic_buckets.browser_wire_in + EXCLUDED.browser_wire_in, \
         browser_wire_out = traffic_buckets.browser_wire_out + EXCLUDED.browser_wire_out, \
         browser_orig_in = traffic_buckets.browser_orig_in + EXCLUDED.browser_orig_in, \
         browser_orig_out = traffic_buckets.browser_orig_out + EXCLUDED.browser_orig_out, \
         tunnel_in = traffic_buckets.tunnel_in + EXCLUDED.tunnel_in, \
         tunnel_out = traffic_buckets.tunnel_out + EXCLUDED.tunnel_out",
    );
    qb.build().execute(&mut **tx).await.map_err(db)?;
    Ok(())
}

/// Every stored row, to seed the registry on start (the cumulative totals continue).
pub async fn load_all(pool: &PgPool) -> Result<Vec<TrafficRow>, StoreError> {
    let rows = sqlx::query_as::<_, (i64, String, i64, i64, i64, i64, i64, i64)>(
        "SELECT account_id, machine_id, browser_wire_in, browser_wire_out, browser_orig_in, browser_orig_out, tunnel_in, tunnel_out FROM traffic",
    )
    .fetch_all(pool)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(account_id, machine_id, a, b, c, d, e, f)| TrafficRow { account_id, machine_id, values: [a as u64, b as u64, c as u64, d as u64, e as u64, f as u64] })
        .collect())
}

/// Delete the hourly buckets older than the 90-day window (the cutoff is the current hour
/// minus 90 days). Returns the number deleted. The ten-minute sweep calls it.
pub async fn prune_buckets(pool: &PgPool, now_ms: u64) -> Result<u64, StoreError> {
    let cutoff = hour_start(now_ms) as i64 - (BUCKET_RETENTION_DAYS as i64 * DAY_MS as i64);
    sqlx::query("DELETE FROM traffic_buckets WHERE hour_start_ms < $1")
        .bind(cutoff)
        .execute(pool)
        .await
        .map(|done| done.rows_affected())
        .map_err(db)
}

/// The six counters summed over a window, with the wire total of both hops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CounterSum {
    pub browser_wire_in: u64,
    pub browser_wire_out: u64,
    pub browser_orig_in: u64,
    pub browser_orig_out: u64,
    pub tunnel_in: u64,
    pub tunnel_out: u64,
    /// Browser wire in/out + tunnel in/out (the same total the admin rows show).
    pub total: u64,
}

impl CounterSum {
    fn from_row((a, b, c, d, e, f): (i64, i64, i64, i64, i64, i64)) -> Self {
        let v = [a.max(0) as u64, b.max(0) as u64, c.max(0) as u64, d.max(0) as u64, e.max(0) as u64, f.max(0) as u64];
        CounterSum {
            browser_wire_in: v[0],
            browser_wire_out: v[1],
            browser_orig_in: v[2],
            browser_orig_out: v[3],
            tunnel_in: v[4],
            tunnel_out: v[5],
            total: v[0] + v[1] + v[4] + v[5],
        }
    }

    fn add(&mut self, other: &CounterSum) {
        self.browser_wire_in += other.browser_wire_in;
        self.browser_wire_out += other.browser_wire_out;
        self.browser_orig_in += other.browser_orig_in;
        self.browser_orig_out += other.browser_orig_out;
        self.tunnel_in += other.tunnel_in;
        self.tunnel_out += other.tunnel_out;
        self.total += other.total;
    }
}

/// One zero-filled trend point: the window's start (ms since the epoch) and its sums.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrendPoint {
    pub ts_ms: u64,
    #[serde(flatten)]
    pub counters: CounterSum,
}

/// The 24h hourly and 30d daily trend, zero-filled (buckets exist only for hours with deltas).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrafficTrend {
    pub hourly: Vec<TrendPoint>,
    pub daily: Vec<TrendPoint>,
}

/// What a pull route answers beside its rows: the selected period's summary, the local
/// today/month/lifetime sums and the trend. account_id None sums every account (the admin
/// monitor); Some binds the member's own rows only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficAggregation {
    pub period: &'static str,
    pub tz_offset: i64,
    /// The sums of the selected period (today, month, or the lifetime total).
    pub summary: CounterSum,
    pub today: CounterSum,
    pub month: CounterSum,
    /// The lifetime cumulative totals (the traffic table, beyond the 90-day window).
    pub total: CounterSum,
    pub trend: TrafficTrend,
}

const SUM_COLUMNS: &str = "COALESCE(SUM(browser_wire_in),0)::bigint, COALESCE(SUM(browser_wire_out),0)::bigint, COALESCE(SUM(browser_orig_in),0)::bigint, COALESCE(SUM(browser_orig_out),0)::bigint, COALESCE(SUM(tunnel_in),0)::bigint, COALESCE(SUM(tunnel_out),0)::bigint";

/// Sum the buckets of one UTC-ms window [start, end), optionally bound to one account.
async fn sum_window(pool: &PgPool, account_id: Option<i64>, start_ms: i64, end_ms: i64) -> Result<CounterSum, StoreError> {
    let row = sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64)>(&format!(
        "SELECT {SUM_COLUMNS} FROM traffic_buckets WHERE hour_start_ms >= $1 AND hour_start_ms < $2 AND ($3::bigint IS NULL OR account_id = $3)"
    ))
    .bind(start_ms)
    .bind(end_ms)
    .bind(account_id)
    .fetch_one(pool)
    .await
    .map_err(db)?;
    Ok(CounterSum::from_row(row))
}

/// The lifetime totals of the cumulative table (one account, or every account).
async fn sum_lifetime(pool: &PgPool, account_id: Option<i64>) -> Result<CounterSum, StoreError> {
    let row = sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64)>(&format!(
        "SELECT {SUM_COLUMNS} FROM traffic WHERE ($1::bigint IS NULL OR account_id = $1)"
    ))
    .bind(account_id)
    .fetch_one(pool)
    .await
    .map_err(db)?;
    Ok(CounterSum::from_row(row))
}

/// The hourly sums of a window, by hour start (only hours with deltas appear).
async fn hourly_rows(pool: &PgPool, account_id: Option<i64>, start_ms: i64, end_ms: i64) -> Result<Vec<(i64, CounterSum)>, StoreError> {
    let rows = sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64, i64)>(&format!(
        "SELECT hour_start_ms, {SUM_COLUMNS} FROM traffic_buckets WHERE hour_start_ms >= $1 AND hour_start_ms <= $2 AND ($3::bigint IS NULL OR account_id = $3) GROUP BY hour_start_ms"
    ))
    .bind(start_ms)
    .bind(end_ms)
    .bind(account_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    Ok(rows.into_iter().map(|(h, a, b, c, d, e, f)| (h, CounterSum::from_row((a, b, c, d, e, f)))).collect())
}

/// Compute the aggregation at now_ms under tz_offset_min (minutes east of UTC, validated
/// by the caller). The local day/month boundaries are shifted by the offset; hour buckets are
/// attributed to the local day of their start, which is exact for whole-hour offsets and
/// approximate by at most one boundary hour for the others (the design's disclosure).
pub async fn aggregate(pool: &PgPool, account_id: Option<i64>, period: Period, tz_offset_min: i64, now_ms: u64) -> Result<TrafficAggregation, StoreError> {
    let offset_ms = tz_offset_min * 60_000;
    let local_now = now_ms as i64 + offset_ms;
    let today_local = local_now.div_euclid(DAY_MS as i64) * DAY_MS as i64;
    let today_start = today_local - offset_ms;
    let (year, month, _) = civil_from_days(local_now.div_euclid(DAY_MS as i64));
    let month_start = days_from_civil(year, month, 1) * DAY_MS as i64 - offset_ms;
    let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    let month_end = days_from_civil(next_year, next_month, 1) * DAY_MS as i64 - offset_ms;

    let today = sum_window(pool, account_id, today_start, today_start + DAY_MS as i64).await?;
    let month = sum_window(pool, account_id, month_start, month_end).await?;
    let total = sum_lifetime(pool, account_id).await?;
    let summary = match period {
        Period::Today => today,
        Period::Month => month,
        Period::All => total,
    };

    // The 24h hourly trend: the current hour and the 23 before it, zero-filled.
    let current_hour = hour_start(now_ms) as i64;
    let hourly_start = current_hour - 23 * HOUR_MS as i64;
    let hourly_map: std::collections::HashMap<i64, CounterSum> = hourly_rows(pool, account_id, hourly_start, current_hour).await?.into_iter().collect();
    let hourly = (0..24)
        .map(|i| {
            let ts = hourly_start + i * HOUR_MS as i64;
            TrendPoint { ts_ms: ts.max(0) as u64, counters: hourly_map.get(&ts).copied().unwrap_or_default() }
        })
        .collect();

    // The 30d daily trend: the current local day and the 29 before it. One query over the
    // window's hours, folded into local days in Rust (a bucket belongs to the day its start
    // falls in under the offset).
    let current_day = local_now.div_euclid(DAY_MS as i64);
    let daily_window_start = (current_day - 29) * DAY_MS as i64 - offset_ms;
    let mut daily_map: std::collections::HashMap<i64, CounterSum> = std::collections::HashMap::new();
    for (hour, sums) in hourly_rows(pool, account_id, daily_window_start, current_hour).await? {
        let day = (hour + offset_ms).div_euclid(DAY_MS as i64);
        if (current_day - 29..=current_day).contains(&day) {
            daily_map.entry(day).or_default().add(&sums);
        }
    }
    let daily = (0..30)
        .map(|i| {
            let day = current_day - 29 + i;
            TrendPoint { ts_ms: (day * DAY_MS as i64 - offset_ms).max(0) as u64, counters: daily_map.get(&day).copied().unwrap_or_default() }
        })
        .collect();

    Ok(TrafficAggregation { period: period.as_str(), tz_offset: tz_offset_min, summary, today, month, total, trend: TrafficTrend { hourly, daily } })
}

/// Days since the Unix epoch to a civil (year, month, day) date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// A civil (year, month, day) date to days since the Unix epoch (the same algorithm's inverse).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hour_bucket_floors_to_the_hour() {
        assert_eq!(hour_start(0), 0);
        assert_eq!(hour_start(3_599_999), 0);
        assert_eq!(hour_start(3_600_000), 3_600_000);
        assert_eq!(hour_start(1_700_000_000_123), 1_700_000_000_123 / HOUR_MS * HOUR_MS);
    }

    #[test]
    fn tz_offsets_are_range_validated() {
        assert_eq!(validate_tz_offset(480), Ok(480));
        assert_eq!(validate_tz_offset(330), Ok(330), "+5:30 is a real offset");
        assert_eq!(validate_tz_offset(345), Ok(345), "+5:45 is a real offset");
        assert_eq!(validate_tz_offset(-720), Ok(-720));
        assert_eq!(validate_tz_offset(840), Ok(840));
        assert!(validate_tz_offset(-721).is_err());
        assert!(validate_tz_offset(841).is_err());
    }

    #[test]
    fn periods_parse_only_the_three_names() {
        assert_eq!(Period::parse("today"), Some(Period::Today));
        assert_eq!(Period::parse("month"), Some(Period::Month));
        assert_eq!(Period::parse("all"), Some(Period::All));
        assert_eq!(Period::parse("week"), None);
        assert_eq!(Period::parse(""), None);
    }

    #[test]
    fn civil_dates_round_trip_at_the_boundaries() {
        // The epoch, a leap day, a year end, a month end, and dates before the epoch.
        for days in [0i64, 1, 59, 60, 365, 18_262, 19_723, 21_456, -1, -719_468] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days, "{days}");
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(18_321), (2020, 2, 29), "a leap day");
        assert_eq!(days_from_civil(2020, 3, 1) - days_from_civil(2020, 2, 1), 29, "a leap February");
        assert_eq!(days_from_civil(2021, 3, 1) - days_from_civil(2021, 2, 1), 28);
        assert_eq!(days_from_civil(2024, 1, 1) - days_from_civil(2023, 1, 1), 365);
        assert_eq!(days_from_civil(2025, 1, 1) - days_from_civil(2024, 1, 1), 366, "a leap year");
    }

    #[test]
    fn counter_sums_add_the_wire_total_of_both_hops() {
        let a = CounterSum::from_row((10, 20, 30, 40, 50, 60));
        assert_eq!(a.total, 10 + 20 + 50 + 60);
        let mut b = a;
        b.add(&CounterSum::from_row((1, 2, 3, 4, 5, 6)));
        assert_eq!(b.browser_wire_in, 11);
        assert_eq!(b.total, a.total + 1 + 2 + 5 + 6);
        // Negative stored values (never written by the flush) clamp to zero, not wrap.
        assert_eq!(CounterSum::from_row((-5, 0, 0, 0, 0, 0)).browser_wire_in, 0);
    }
}
