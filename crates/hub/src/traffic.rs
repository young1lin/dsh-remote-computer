//! Per-account × machine traffic accounting (the design `docs/designs/hub-traffic-2026-12-07.md`).
//!
//! The relay attributes every stream to an account and a machine; this registry accumulates
//! six byte counters per pair. The hot path only does relaxed atomic adds (no lock, no
//! allocation per frame); a background task drains deltas to PostgreSQL, and the admin API
//! reads the cumulative totals. Without a database the counters stay in memory.
//!
//! The counters: browser-hop WIRE bytes (the compressed bytes on the phone's socket) and
//! ORIGINAL message bytes (the logical content, showing the compression saving), inbound and
//! outbound; and the tunnel-hop payload bytes of the stream (gate↔Hub), inbound and outbound.
//! Tunnel frame overhead is shared per machine and not attributed to an account.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The six cumulative byte counters of one account × machine pair. Shared with the streams
/// that add to them; the atomics are public so the hot path adds without a method call.
#[derive(Debug, Default)]
pub struct Counters {
    /// Shared with the browser codec, which adds the wire bytes it reads/writes.
    pub browser_wire_in: Arc<AtomicU64>,
    pub browser_wire_out: Arc<AtomicU64>,
    pub browser_orig_in: AtomicU64,
    pub browser_orig_out: AtomicU64,
    pub tunnel_in: AtomicU64,
    pub tunnel_out: AtomicU64,
}

impl Counters {
    /// The six values in a fixed order: wire in/out, original in/out, tunnel in/out.
    pub fn snapshot(&self) -> [u64; 6] {
        [
            self.browser_wire_in.load(Ordering::Relaxed),
            self.browser_wire_out.load(Ordering::Relaxed),
            self.browser_orig_in.load(Ordering::Relaxed),
            self.browser_orig_out.load(Ordering::Relaxed),
            self.tunnel_in.load(Ordering::Relaxed),
            self.tunnel_out.load(Ordering::Relaxed),
        ]
    }

    fn set(&self, values: [u64; 6]) {
        self.browser_wire_in.store(values[0], Ordering::Relaxed);
        self.browser_wire_out.store(values[1], Ordering::Relaxed);
        self.browser_orig_in.store(values[2], Ordering::Relaxed);
        self.browser_orig_out.store(values[3], Ordering::Relaxed);
        self.tunnel_in.store(values[4], Ordering::Relaxed);
        self.tunnel_out.store(values[5], Ordering::Relaxed);
    }
}

/// One account × machine row of cumulative totals.
#[derive(Clone, Debug)]
pub struct TrafficRow {
    pub account_id: i64,
    pub machine_id: String,
    /// wire in/out, original in/out, tunnel in/out.
    pub values: [u64; 6],
}

/// The bytes added since the last flush, for one upsert.
#[derive(Clone, Debug)]
pub struct TrafficDelta {
    pub account_id: i64,
    pub machine_id: String,
    pub add: [u64; 6],
}

struct Entry {
    counters: Arc<Counters>,
    /// The values already flushed to the database; the delta is current minus this.
    flushed: [u64; 6],
}

/// The registry. Clones share the entries.
#[derive(Clone, Default)]
pub struct Traffic {
    entries: Arc<Mutex<HashMap<(i64, String), Entry>>>,
}

impl Traffic {
    /// The counters of one pair, created empty on first use. A stream holds the returned Arc
    /// for its lifetime and adds to it directly.
    pub fn entry(&self, account_id: i64, machine_id: &str) -> Arc<Counters> {
        let mut entries = self.entries.lock().expect("traffic registry");
        entries
            .entry((account_id, machine_id.to_owned()))
            .or_insert_with(|| Entry { counters: Arc::new(Counters::default()), flushed: [0; 6] })
            .counters
            .clone()
    }

    /// Seed a pair from the database on start, so cumulative totals continue across restarts.
    /// The flushed mark moves with it, so the seed is not flushed back as a delta.
    pub fn seed(&self, account_id: i64, machine_id: &str, values: [u64; 6]) {
        let mut entries = self.entries.lock().expect("traffic registry");
        let entry = entries
            .entry((account_id, machine_id.to_owned()))
            .or_insert_with(|| Entry { counters: Arc::new(Counters::default()), flushed: [0; 6] });
        entry.counters.set(values);
        entry.flushed = values;
    }

    /// Every pair's cumulative totals (the admin API reads this).
    pub fn snapshot(&self) -> Vec<TrafficRow> {
        let entries = self.entries.lock().expect("traffic registry");
        let mut rows: Vec<TrafficRow> = entries
            .iter()
            .map(|((account_id, machine_id), entry)| TrafficRow { account_id: *account_id, machine_id: machine_id.clone(), values: entry.counters.snapshot() })
            .collect();
        rows.sort_by(|a, b| a.account_id.cmp(&b.account_id).then(a.machine_id.cmp(&b.machine_id)));
        rows
    }

    /// Put failed deltas back so the next drain re-includes them: a flush that did not persist
    /// must not lose its bytes (the flushed mark retreats by the delta).
    pub fn restore_deltas(&self, deltas: &[TrafficDelta]) {
        let mut entries = self.entries.lock().expect("traffic registry");
        for d in deltas {
            if let Some(entry) = entries.get_mut(&(d.account_id, d.machine_id.clone())) {
                for i in 0..6 {
                    entry.flushed[i] = entry.flushed[i].saturating_sub(d.add[i]);
                }
            }
        }
    }

    /// The bytes added since the last drain, advancing the flushed mark. The flush task upserts
    /// these; a pair with no new bytes is omitted.
    pub fn drain_deltas(&self) -> Vec<TrafficDelta> {
        let mut entries = self.entries.lock().expect("traffic registry");
        let mut deltas = Vec::new();
        for ((account_id, machine_id), entry) in entries.iter_mut() {
            let current = entry.counters.snapshot();
            let add = [
                current[0] - entry.flushed[0],
                current[1] - entry.flushed[1],
                current[2] - entry.flushed[2],
                current[3] - entry.flushed[3],
                current[4] - entry.flushed[4],
                current[5] - entry.flushed[5],
            ];
            if add != [0; 6] {
                deltas.push(TrafficDelta { account_id: *account_id, machine_id: machine_id.clone(), add });
                entry.flushed = current;
            }
        }
        deltas.sort_by(|a, b| a.account_id.cmp(&b.account_id).then(a.machine_id.cmp(&b.machine_id)));
        deltas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_accumulate_per_pair_and_drain_deltas() {
        let traffic = Traffic::default();
        let a = traffic.entry(7, "m1");
        let b = traffic.entry(8, "m1");
        a.browser_wire_out.fetch_add(100, Ordering::Relaxed);
        a.tunnel_in.fetch_add(40, Ordering::Relaxed);
        b.browser_wire_in.fetch_add(5, Ordering::Relaxed);
        // The same pair shares one counter.
        traffic.entry(7, "m1").browser_orig_out.fetch_add(200, Ordering::Relaxed);
        let rows = traffic.snapshot();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].values, [0, 100, 0, 200, 40, 0]);
        assert_eq!(rows[1].values, [5, 0, 0, 0, 0, 0]);
        let deltas = traffic.drain_deltas();
        assert_eq!(deltas.len(), 2);
        assert_eq!(deltas[0].add, [0, 100, 0, 200, 40, 0]);
        // A second drain with no new bytes is empty.
        assert!(traffic.drain_deltas().is_empty());
        // New bytes after a drain come out as the next delta.
        a.tunnel_out.fetch_add(9, Ordering::Relaxed);
        let next = traffic.drain_deltas();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].add, [0, 0, 0, 0, 0, 9]);
        // The cumulative snapshot keeps the total.
        assert_eq!(traffic.snapshot()[0].values, [0, 100, 0, 200, 40, 9]);
    }

    #[test]
    fn seeding_continues_totals_without_reflushing() {
        let traffic = Traffic::default();
        traffic.seed(7, "m1", [10, 20, 30, 40, 50, 60]);
        assert!(traffic.drain_deltas().is_empty(), "the seed is not a delta");
        traffic.entry(7, "m1").browser_wire_out.fetch_add(5, Ordering::Relaxed);
        let deltas = traffic.drain_deltas();
        assert_eq!(deltas[0].add, [0, 5, 0, 0, 0, 0]);
        assert_eq!(traffic.snapshot()[0].values, [10, 25, 30, 40, 50, 60]);
    }
}