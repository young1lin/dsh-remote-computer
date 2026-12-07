//! The hourly traffic buckets and the pull aggregation (T1 of
//! docs/designs/hub-event-bus-2026-12-07.md): the 5s flush writes the cumulative totals and
//! the current hour bucket in ONE transaction, the aggregation sums the local today/month
//! and the zero-filled 24h/30d trend under a tzOffset of minutes east of UTC, and the prune
//! keeps 90 days. Runs against real PostgreSQL only when DRC_PG_URL is set (a scratch
//! database: the Hub applies its migrations to the database it is given).

use std::sync::atomic::Ordering;

use dsh_remote_hub::{dotenv, store::Store, traffic::Traffic, traffic_store};
use sqlx::postgres::PgPool;

/// 2023-11-15T00:00:00Z exactly on an hour boundary: a fixed clock the expectations name.
const NOW: u64 = 1_700_006_400_000;
const HOUR: u64 = traffic_store::HOUR_MS;
const DAY: u64 = traffic_store::DAY_MS;

/// A connected pool (migrations applied) and a fresh account, or None with a note when
/// DRC_PG_URL is unset. The account name is unique per call so parallel tests never share rows.
async fn fixture(tag: &str) -> Option<(PgPool, i64, String)> {
    let Some(pg) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("skipped: DRC_PG_URL is not set");
        return None;
    };
    let store = Store::connect(&pg).await.expect("connect + migrate");
    let pool = store.pool().expect("a connected store has a pool").clone();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let name = format!("buckets-{tag}-{}-{nanos}", std::process::id());
    let id: i64 = sqlx::query_scalar("INSERT INTO accounts (name) VALUES ($1) RETURNING id")
        .bind(&name)
        .fetch_one(&pool)
        .await
        .expect("the account row");
    Some((pool, id, name))
}

async fn cleanup(pool: &PgPool, name: &str) {
    // The account cascades its traffic and bucket rows.
    sqlx::query("DELETE FROM accounts WHERE name = $1").bind(name).execute(pool).await.unwrap();
}

/// Seed one bucket row directly (the aggregation tests name the hours they need).
async fn seed_bucket(pool: &PgPool, account: i64, machine: &str, hour_ms: u64, values: [u64; 6]) {
    sqlx::query(
        "INSERT INTO traffic_buckets (account_id, machine_id, hour_start_ms, browser_wire_in, browser_wire_out, browser_orig_in, browser_orig_out, tunnel_in, tunnel_out) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(account)
    .bind(machine)
    .bind(hour_ms as i64)
    .bind(values[0] as i64)
    .bind(values[1] as i64)
    .bind(values[2] as i64)
    .bind(values[3] as i64)
    .bind(values[4] as i64)
    .bind(values[5] as i64)
    .execute(pool)
    .await
    .expect("the bucket row");
}

async fn bucket_values(pool: &PgPool, account: i64, machine: &str, hour_ms: u64) -> Option<[u64; 6]> {
    let row = sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64)>(
        "SELECT browser_wire_in, browser_wire_out, browser_orig_in, browser_orig_out, tunnel_in, tunnel_out FROM traffic_buckets WHERE account_id = $1 AND machine_id = $2 AND hour_start_ms = $3",
    )
    .bind(account)
    .bind(machine)
    .bind(hour_ms as i64)
    .fetch_optional(pool)
    .await
    .unwrap();
    row.map(|(a, b, c, d, e, f)| [a as u64, b as u64, c as u64, d as u64, e as u64, f as u64])
}

async fn traffic_values(pool: &PgPool, account: i64, machine: &str) -> Option<[u64; 6]> {
    let row = sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64)>(
        "SELECT browser_wire_in, browser_wire_out, browser_orig_in, browser_orig_out, tunnel_in, tunnel_out FROM traffic WHERE account_id = $1 AND machine_id = $2",
    )
    .bind(account)
    .bind(machine)
    .fetch_optional(pool)
    .await
    .unwrap();
    row.map(|(a, b, c, d, e, f)| [a as u64, b as u64, c as u64, d as u64, e as u64, f as u64])
}

/// The flush adds the deltas to BOTH tables in one transaction, at the hour of the flush;
/// a second flush adds to both again; an idle drain writes nothing.
#[tokio::test]
async fn the_flush_writes_totals_and_the_hour_bucket_together() {
    let Some((pool, account, name)) = fixture("flush").await else { return };
    let machine = format!("{name}-m");
    let traffic = Traffic::default();
    traffic.entry(account, &machine).browser_wire_out.fetch_add(100, Ordering::Relaxed);
    traffic.entry(account, &machine).tunnel_in.fetch_add(40, Ordering::Relaxed);
    traffic_store::flush_deltas(&pool, &traffic.drain_deltas(), NOW).await.expect("the flush");
    assert_eq!(traffic_values(&pool, account, &machine).await, Some([0, 100, 0, 0, 40, 0]));
    assert_eq!(bucket_values(&pool, account, &machine, traffic_store::hour_start(NOW)).await, Some([0, 100, 0, 0, 40, 0]));
    // A second flush in the same hour adds to the same bucket and the same totals.
    traffic.entry(account, &machine).browser_wire_out.fetch_add(5, Ordering::Relaxed);
    traffic_store::flush_deltas(&pool, &traffic.drain_deltas(), NOW + 1_000).await.expect("the second flush");
    assert_eq!(traffic_values(&pool, account, &machine).await, Some([0, 105, 0, 0, 40, 0]));
    assert_eq!(bucket_values(&pool, account, &machine, traffic_store::hour_start(NOW)).await, Some([0, 105, 0, 0, 40, 0]));
    // The next hour opens a new bucket; the totals keep growing.
    traffic.entry(account, &machine).tunnel_out.fetch_add(9, Ordering::Relaxed);
    traffic_store::flush_deltas(&pool, &traffic.drain_deltas(), NOW + HOUR).await.expect("the next hour");
    assert_eq!(bucket_values(&pool, account, &machine, NOW + HOUR).await, Some([0, 0, 0, 0, 0, 9]));
    assert_eq!(traffic_values(&pool, account, &machine).await, Some([0, 105, 0, 0, 40, 9]));
    // An idle drain writes no rows.
    traffic_store::flush_deltas(&pool, &traffic.drain_deltas(), NOW + 2 * HOUR).await.expect("the idle flush");
    assert_eq!(bucket_values(&pool, account, &machine, NOW + 2 * HOUR).await, None);
    cleanup(&pool, &name).await;
}

/// One transaction: when the bucket write fails after the totals write succeeded, the totals
/// write rolls back too (a temporary trigger refuses one machine's bucket insert).
#[tokio::test]
async fn a_failed_bucket_write_rolls_back_the_totals_write() {
    let Some((pool, account, name)) = fixture("atomic").await else { return };
    let machine = format!("{name}-fail-bucket");
    sqlx::query("CREATE FUNCTION traffic_buckets_refuse_test() RETURNS trigger AS $$ BEGIN IF NEW.machine_id LIKE '%-fail-bucket' THEN RAISE EXCEPTION 'test refusal'; END IF; RETURN NEW; END; $$ LANGUAGE plpgsql")
        .execute(&pool).await.unwrap();
    sqlx::query("CREATE TRIGGER traffic_buckets_refuse_test BEFORE INSERT ON traffic_buckets FOR EACH ROW EXECUTE FUNCTION traffic_buckets_refuse_test()")
        .execute(&pool).await.unwrap();
    let traffic = Traffic::default();
    traffic.entry(account, &machine).browser_wire_in.fetch_add(7, Ordering::Relaxed);
    let result = traffic_store::flush_deltas(&pool, &traffic.drain_deltas(), NOW).await;
    assert!(result.is_err(), "the bucket refusal fails the flush");
    assert_eq!(traffic_values(&pool, account, &machine).await, None, "the totals write rolled back with the bucket write");
    assert_eq!(bucket_values(&pool, account, &machine, traffic_store::hour_start(NOW)).await, None);
    sqlx::query("DROP TRIGGER IF EXISTS traffic_buckets_refuse_test ON traffic_buckets").execute(&pool).await.unwrap();
    sqlx::query("DROP FUNCTION IF EXISTS traffic_buckets_refuse_test()").execute(&pool).await.unwrap();
    cleanup(&pool, &name).await;
}

/// A flush of an unknown account fails on the FK and leaves neither table written.
#[tokio::test]
async fn a_flush_of_an_unknown_account_writes_nothing() {
    let Some((pool, _account, name)) = fixture("fk").await else { return };
    let machine = format!("{name}-ghost");
    let deltas = vec![dsh_remote_hub::traffic::TrafficDelta { account_id: 999_999_999, machine_id: machine.clone(), add: [1, 2, 3, 4, 5, 6] }];
    assert!(traffic_store::flush_deltas(&pool, &deltas, NOW).await.is_err());
    assert_eq!(traffic_values(&pool, 999_999_999, &machine).await, None);
    assert_eq!(bucket_values(&pool, 999_999_999, &machine, traffic_store::hour_start(NOW)).await, None);
    cleanup(&pool, &name).await;
}

/// The aggregation under +480 (the owner's offset, exact): the local today and month sums,
/// the zero-filled 24h hourly and 30d daily trend, and the account binding. NOW is
/// 2023-11-15T00:00Z = 08:00 local; the local day began 2023-11-14T16:00Z, the local month
/// 2023-10-31T16:00Z.
#[tokio::test]
async fn aggregation_today_month_and_trend_under_plus480() {
    let Some((pool, account, name)) = fixture("agg480").await else { return };
    let machine = format!("{name}-m");
    let today_start = NOW - 8 * HOUR; // 2023-11-14T16:00Z
    let month_start = 1_698_768_000_000; // 2023-10-31T16:00Z = 2023-11-01T00:00+08
    seed_bucket(&pool, account, &machine, today_start, [100, 200, 0, 0, 10, 20]).await; // local 00:00 today
    seed_bucket(&pool, account, &machine, today_start + 5 * HOUR, [0, 50, 0, 0, 0, 0]).await; // local 05:00 today
    seed_bucket(&pool, account, &machine, today_start - HOUR, [7, 0, 0, 0, 0, 0]).await; // local 23:00 yesterday
    seed_bucket(&pool, account, &machine, month_start, [0, 1000, 0, 0, 0, 0]).await; // local Nov 1 00:00
    seed_bucket(&pool, account, &machine, month_start - HOUR, [999, 0, 0, 0, 0, 0]).await; // local Oct 31 23:00
    seed_bucket(&pool, account, &machine, NOW - 91 * DAY, [5000, 0, 0, 0, 0, 0]).await; // beyond the window
    // Another account's bucket today: the member's sums must not see it.
    let other: i64 = sqlx::query_scalar("INSERT INTO accounts (name) VALUES ($1) RETURNING id").bind(format!("{name}-other")).fetch_one(&pool).await.unwrap();
    seed_bucket(&pool, other, &machine, today_start, [1, 0, 0, 0, 0, 0]).await;

    let agg = traffic_store::aggregate(&pool, Some(account), traffic_store::Period::Today, 480, NOW).await.expect("the aggregation");
    assert_eq!(agg.period, "today");
    assert_eq!(agg.tz_offset, 480);
    assert_eq!((agg.today.browser_wire_in, agg.today.browser_wire_out, agg.today.tunnel_in, agg.today.tunnel_out, agg.today.total), (100, 250, 10, 20, 380));
    assert_eq!(agg.summary, agg.today, "the selected period is the summary");
    assert_eq!((agg.month.browser_wire_in, agg.month.browser_wire_out, agg.month.total), (107, 1250, 1387));
    assert_eq!(agg.total, traffic_store::CounterSum::default(), "no cumulative rows were written");

    // The hourly trend: 24 points ending at the current hour, zero-filled.
    assert_eq!(agg.trend.hourly.len(), 24);
    assert_eq!(agg.trend.hourly.last().unwrap().ts_ms, NOW);
    assert_eq!(agg.trend.hourly.first().unwrap().ts_ms, NOW - 23 * HOUR);
    let at = |ts: u64| agg.trend.hourly.iter().find(|p| p.ts_ms == ts).expect("the hour point");
    assert_eq!(at(today_start).counters.browser_wire_in, 100);
    assert_eq!(at(today_start + 5 * HOUR).counters.browser_wire_out, 50);
    assert_eq!(at(today_start - HOUR).counters.browser_wire_in, 7);
    assert_eq!(at(NOW).counters, traffic_store::CounterSum::default(), "an hour without deltas is zero");
    assert_eq!(agg.trend.hourly.iter().filter(|p| p.counters == traffic_store::CounterSum::default()).count(), 21);

    // The daily trend: 30 local days ending today, zero-filled; the old bucket is outside.
    assert_eq!(agg.trend.daily.len(), 30);
    assert_eq!(agg.trend.daily.last().unwrap().ts_ms, today_start);
    let day = |ts: u64| agg.trend.daily.iter().find(|p| p.ts_ms == ts).expect("the day point");
    assert_eq!(day(today_start).counters.total, 380);
    assert_eq!(day(today_start - DAY).counters.browser_wire_in, 7, "yesterday local");
    assert_eq!(day(month_start).counters.browser_wire_out, 1000);
    assert_eq!(day(month_start - DAY).counters.browser_wire_in, 999, "Oct 31 local is inside the 30 days");
    assert_eq!(agg.trend.daily.iter().filter(|p| p.counters == traffic_store::CounterSum::default()).count(), 26);

    // The admin view (no account binding) includes both accounts; the member view stays own.
    // The shared test database holds other tests' rows in parallel, so the cross-account sum
    // is asserted relative (at least this test's two accounts), never as an absolute.
    let all = traffic_store::aggregate(&pool, None, traffic_store::Period::Today, 480, NOW).await.unwrap();
    assert!(all.today.browser_wire_in >= 101, "the admin view includes both accounts: {}", all.today.browser_wire_in);
    assert_eq!(agg.today.browser_wire_in, 100, "the member view never sees the other account");
    let month_agg = traffic_store::aggregate(&pool, Some(account), traffic_store::Period::Month, 480, NOW).await.unwrap();
    assert_eq!(month_agg.summary, month_agg.month);
    sqlx::query("DELETE FROM accounts WHERE name = $1").bind(format!("{name}-other")).execute(&pool).await.unwrap();
    cleanup(&pool, &name).await;
}

/// +5:30 (330 minutes, a non-whole-hour offset): the local day boundary falls inside an hour
/// bucket; the bucket is attributed to the local day of its START (the disclosed approximation
/// of at most one boundary hour). NOW = 2023-11-15T00:00Z = 05:30 local; the local day began
/// 2023-11-14T18:30Z.
#[tokio::test]
async fn a_half_hour_offset_attributes_the_boundary_hour_by_its_start() {
    let Some((pool, account, name)) = fixture("agg330").await else { return };
    let machine = format!("{name}-m");
    let today_start = NOW - 5 * HOUR - HOUR / 2; // 2023-11-14T18:30Z
    seed_bucket(&pool, account, &machine, NOW - 6 * HOUR, [10, 0, 0, 0, 0, 0]).await; // 18:00Z = local 23:30 yesterday
    seed_bucket(&pool, account, &machine, NOW - 5 * HOUR, [20, 0, 0, 0, 0, 0]).await; // 19:00Z = local 00:30 today
    let agg = traffic_store::aggregate(&pool, Some(account), traffic_store::Period::Today, 330, NOW).await.unwrap();
    assert_eq!(agg.today.browser_wire_in, 20, "the 19:00Z bucket is today local");
    assert_eq!(agg.trend.daily.last().unwrap().ts_ms, today_start);
    assert_eq!(agg.trend.daily.last().unwrap().counters.browser_wire_in, 20);
    assert_eq!(agg.trend.daily[28].counters.browser_wire_in, 10, "the 18:00Z bucket stays with yesterday by its start (the boundary approximation)");
    cleanup(&pool, &name).await;
}

/// The prune keeps the 90-day window: the cutoff is the current hour minus 90 days; a bucket
/// before it goes, one at it stays.
#[tokio::test]
async fn the_prune_keeps_ninety_days() {
    let Some((pool, account, name)) = fixture("prune").await else { return };
    let machine = format!("{name}-m");
    let cutoff = traffic_store::hour_start(NOW) - 90 * DAY;
    seed_bucket(&pool, account, &machine, cutoff - HOUR, [1, 0, 0, 0, 0, 0]).await;
    seed_bucket(&pool, account, &machine, cutoff, [2, 0, 0, 0, 0, 0]).await;
    seed_bucket(&pool, account, &machine, NOW, [3, 0, 0, 0, 0, 0]).await;
    let deleted = traffic_store::prune_buckets(&pool, NOW).await.expect("the prune");
    assert!(deleted >= 1);
    assert_eq!(bucket_values(&pool, account, &machine, cutoff - HOUR).await, None);
    assert_eq!(bucket_values(&pool, account, &machine, cutoff).await, Some([2, 0, 0, 0, 0, 0]));
    assert_eq!(bucket_values(&pool, account, &machine, NOW).await, Some([3, 0, 0, 0, 0, 0]));
    cleanup(&pool, &name).await;
}

/// The buckets are durable and the cumulative seed continues across a reload: a fresh registry
/// seeded from the table does not reflush the seed, and the hour rows survive.
#[tokio::test]
async fn buckets_survive_a_reload_and_the_seed_continues() {
    let Some((pool, account, name)) = fixture("reload").await else { return };
    let machine = format!("{name}-m");
    let traffic = Traffic::default();
    traffic.entry(account, &machine).browser_wire_in.fetch_add(11, Ordering::Relaxed);
    traffic.entry(account, &machine).tunnel_out.fetch_add(22, Ordering::Relaxed);
    traffic_store::flush_deltas(&pool, &traffic.drain_deltas(), NOW).await.expect("the flush");
    let rows = traffic_store::load_all(&pool).await.expect("the rows load");
    let reloaded = Traffic::default();
    for row in &rows {
        reloaded.seed(row.account_id, &row.machine_id, row.values);
    }
    assert!(reloaded.drain_deltas().is_empty(), "the seed is not a delta");
    assert_eq!(bucket_values(&pool, account, &machine, traffic_store::hour_start(NOW)).await, Some([11, 0, 0, 0, 0, 22]));
    // The lifetime total comes from the cumulative table, beyond the bucket window.
    let agg = traffic_store::aggregate(&pool, Some(account), traffic_store::Period::All, 0, NOW).await.unwrap();
    assert_eq!(agg.total.browser_wire_in, 11);
    assert_eq!(agg.total.tunnel_out, 22);
    assert_eq!(agg.summary, agg.total);
    cleanup(&pool, &name).await;
}
