//! The live traffic sampler (docs/designs/hub-event-bus-2026-12-07.md, section 5.1, T2).
//!
//! A one-second task reads Traffic::snapshot() (the cumulative counters - it NEVER drains
//! deltas, the 5s flush owns those) and diffs it against its OWN previous snapshot: the
//! per-account aggregate and per-machine byte rates. Each account keeps a 180-point ring
//! (the ECG window) for its aggregate and each machine; the rings feed the bus traffic
//! snapshot and the live binary samples. The first tick only establishes the baseline (a
//! seeded cumulative total is never a rate spike). Rings are evicted when idle past a TTL,
//! when an account or machine is removed, and past a cap, so an idle Hub holds no rings.
//!
//! Spawned AFTER the cumulative seed (main.rs and the test rig), so the baseline is the
//! restored total, not zero.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::bus::{Bus, BusEvent, TrafficSample};
use crate::traffic::Traffic;

/// The sampling interval.
pub const TICK_MS: u64 = 1_000;
/// The ring window: three minutes of one-second points (the ECG).
pub const RING_POINTS: usize = 180;
/// A ring with no traffic for this long is evicted (idle-silent, D7).
pub const IDLE_TTL_MS: u64 = 10 * 60_000;
/// The most accounts the sampler keeps rings for (the least recently active goes past it).
pub const MAX_ACCOUNTS: usize = 4096;
/// The most machines one account keeps rings for (the slot byte bounds it anyway).
pub const MAX_MACHINES_PER_ACCOUNT: usize = 255;

#[derive(Default)]
struct Ring {
    points: VecDeque<TrafficSample>,
}

impl Ring {
    fn push(&mut self, sample: TrafficSample) {
        if self.points.len() >= RING_POINTS {
            self.points.pop_front();
        }
        self.points.push_back(sample);
    }
}

#[derive(Default)]
struct AccountRings {
    aggregate: Ring,
    machines: HashMap<String, Ring>,
    /// The last tick any of the account's counters grew (the idle TTL reads it).
    last_active_ms: u64,
}

#[derive(Default)]
struct State {
    /// The previous cumulative snapshot per pair (the sampler's own, never the flush's).
    prev: HashMap<(i64, String), [u64; 6]>,
    prev_at_ms: u64,
    /// The first tick happened (the baseline is set even when the snapshot was empty).
    baselined: bool,
    accounts: HashMap<i64, AccountRings>,
}

/// The sampler. Clones share the rings and the previous snapshot.
#[derive(Clone)]
pub struct Sampler {
    traffic: Arc<Traffic>,
    state: Arc<Mutex<State>>,
}

impl Sampler {
    pub fn new(traffic: Arc<Traffic>) -> Self {
        Sampler { traffic, state: Arc::new(Mutex::new(State::default())) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One tick at now_ms: diff the cumulative snapshot against the previous one, push the
    /// rates into the rings, evict the idle and the excess, and return the samples to publish
    /// (per account: the aggregate first, then each machine). The first tick establishes the
    /// baseline and returns nothing; a pair seen for the first time is baselined, never spiked.
    pub fn tick(&self, now_ms: u64) -> Vec<(i64, Vec<TrafficSample>)> {
        let snapshot = self.traffic.snapshot();
        let mut state = self.lock();
        if !state.baselined {
            // The first tick: the baseline is the cumulative total (the seed included).
            state.prev = snapshot.into_iter().map(|row| ((row.account_id, row.machine_id), row.values)).collect();
            state.prev_at_ms = now_ms;
            state.baselined = true;
            return Vec::new();
        }
        let elapsed_ms = now_ms.saturating_sub(state.prev_at_ms).max(1);
        // Per-account and per-machine deltas of the pairs the previous snapshot knew.
        let mut account_delta: HashMap<i64, [u64; 4]> = HashMap::new();
        let mut machine_delta: HashMap<(i64, String), [u64; 4]> = HashMap::new();
        let mut next_prev: HashMap<(i64, String), [u64; 6]> = HashMap::with_capacity(snapshot.len());
        for row in snapshot {
            let key = (row.account_id, row.machine_id.clone());
            let Some(prev) = state.prev.get(&key) else {
                // A pair the baseline did not know: baseline it, no rate this tick.
                next_prev.insert(key, row.values);
                continue;
            };
            let delta = [
                row.values[0].saturating_sub(prev[0]),
                row.values[1].saturating_sub(prev[1]),
                row.values[4].saturating_sub(prev[4]),
                row.values[5].saturating_sub(prev[5]),
            ];
            next_prev.insert(key.clone(), row.values);
            if delta == [0; 4] {
                continue;
            }
            let entry = account_delta.entry(row.account_id).or_insert([0; 4]);
            for i in 0..4 {
                entry[i] = entry[i].saturating_add(delta[i]);
            }
            machine_delta.insert(key, delta);
        }
        state.prev = next_prev;
        state.prev_at_ms = now_ms;

        let rate = |delta: [u64; 4]| -> [u32; 4] {
            delta.map(|bytes| ((bytes as u128 * 1000 / elapsed_ms as u128).min(u32::MAX as u128)) as u32)
        };

        // The active accounts' rings live (created empty here); mark them before eviction.
        for account in account_delta.keys() {
            state.accounts.entry(*account).or_default().last_active_ms = now_ms;
        }
        // Evict the idle BEFORE publishing: an evicted account publishes nothing this tick.
        let idle: Vec<i64> = state.accounts.iter().filter(|(_, rings)| now_ms.saturating_sub(rings.last_active_ms) > IDLE_TTL_MS).map(|(a, _)| *a).collect();
        for account in idle {
            state.accounts.remove(&account);
        }
        for (_, rings) in state.accounts.iter_mut() {
            let stale: Vec<String> = rings.machines.iter().filter(|(_, ring)| ring.points.back().map_or(true, |p| now_ms.saturating_sub(p.ts_ms) > IDLE_TTL_MS)).map(|(m, _)| m.clone()).collect();
            for machine in stale {
                rings.machines.remove(&machine);
            }
        }

        // Push the points: every account with a ring gets a point each tick (a zero rate is
        // the flat line of the ECG); a new ring starts only when there is traffic.
        let mut out: Vec<(i64, Vec<TrafficSample>)> = Vec::new();
        let active_accounts: Vec<i64> = account_delta.keys().copied().collect();
        for account in active_accounts {
            let rings = state.accounts.entry(account).or_default();
            let delta = account_delta[&account];
            let aggregate = TrafficSample { machine_id: None, ts_ms: now_ms, rates: rate(delta) };
            rings.aggregate.push(aggregate.clone());
            let mut samples = vec![aggregate];
            for ((_a, machine), d) in machine_delta.iter().filter(|((a, _), _)| *a == account) {
                let sample = TrafficSample { machine_id: Some(machine.clone()), ts_ms: now_ms, rates: rate(*d) };
                rings.machines.entry(machine.clone()).or_default().push(sample.clone());
                samples.push(sample);
            }
            // A machine with no delta this tick still gets a zero point while its ring lives.
            for (machine, ring) in rings.machines.iter_mut() {
                if !machine_delta.contains_key(&(account, machine.clone())) {
                    let sample = TrafficSample { machine_id: Some(machine.clone()), ts_ms: now_ms, rates: [0; 4] };
                    ring.push(sample.clone());
                    samples.push(sample);
                }
            }
            out.push((account, samples));
        }
        // Accounts whose rings live but had no delta: a zero aggregate point (the flat line).
        for (account, rings) in state.accounts.iter_mut() {
            if account_delta.contains_key(account) {
                continue;
            }
            let aggregate = TrafficSample { machine_id: None, ts_ms: now_ms, rates: [0; 4] };
            rings.aggregate.push(aggregate.clone());
            let mut samples = vec![aggregate];
            for (machine, ring) in rings.machines.iter_mut() {
                let sample = TrafficSample { machine_id: Some(machine.clone()), ts_ms: now_ms, rates: [0; 4] };
                ring.push(sample.clone());
                samples.push(sample);
            }
            out.push((*account, samples));
        }

        // The caps after the push (the least recently active goes).
        for (_, rings) in state.accounts.iter_mut() {
            while rings.machines.len() > MAX_MACHINES_PER_ACCOUNT {
                let oldest = rings.machines.iter().min_by_key(|(_, ring)| ring.points.back().map_or(0, |p| p.ts_ms)).map(|(m, _)| m.clone());
                match oldest {
                    Some(m) => { rings.machines.remove(&m); }
                    None => break,
                }
            }
        }
        while state.accounts.len() > MAX_ACCOUNTS {
            let oldest = state.accounts.iter().min_by_key(|(_, rings)| rings.last_active_ms).map(|(a, _)| *a);
            match oldest {
                Some(a) => { state.accounts.remove(&a); }
                None => break,
            }
        }
        out
    }

    /// The ring of one account's aggregate (machine None) or one machine, oldest first: the
    /// bus traffic snapshot. Empty when the account has no ring.
    pub fn ring(&self, account_id: i64, machine: Option<&str>) -> Vec<TrafficSample> {
        let state = self.lock();
        let Some(rings) = state.accounts.get(&account_id) else { return Vec::new() };
        match machine {
            None => rings.aggregate.points.iter().cloned().collect(),
            Some(m) => rings.machines.get(&m.to_ascii_lowercase()).map(|ring| ring.points.iter().cloned().collect()).unwrap_or_default(),
        }
    }

    /// Every ring of an account (the aggregate first, then the machines by id): the snapshot
    /// of a machine:"all" traffic subscription.
    pub fn rings_all(&self, account_id: i64) -> Vec<TrafficSample> {
        let state = self.lock();
        let Some(rings) = state.accounts.get(&account_id) else { return Vec::new() };
        let mut out: Vec<TrafficSample> = rings.aggregate.points.iter().cloned().collect();
        let mut machines: Vec<&String> = rings.machines.keys().collect();
        machines.sort();
        for machine in machines {
            out.extend(rings.machines[machine].points.iter().cloned());
        }
        out
    }

    /// The machines an account has rings for (the subscribe ack assigns their slots).
    pub fn machines(&self, account_id: i64) -> Vec<String> {
        let state = self.lock();
        let mut machines: Vec<String> = state.accounts.get(&account_id).map(|r| r.machines.keys().cloned().collect()).unwrap_or_default();
        machines.sort();
        machines
    }

    /// An account was removed: its rings go at once (the idle TTL would also take them).
    pub fn evict_account(&self, account_id: i64) {
        self.lock().accounts.remove(&account_id);
    }

    /// A machine was removed: its ring goes (the account's aggregate continues).
    pub fn evict_machine(&self, account_id: i64, machine_id: &str) {
        if let Some(rings) = self.lock().accounts.get_mut(&account_id) {
            rings.machines.remove(&machine_id.to_ascii_lowercase());
        }
    }

    /// The accounts with rings right now (a test and health measure).
    pub fn account_count(&self) -> usize {
        self.lock().accounts.len()
    }
}

/// The one-second loop: tick, publish each sample to its account's bus channel. Spawned AFTER
/// the cumulative seed so the first tick baselines the restored totals (no seed spike).
pub async fn run(sampler: Arc<Sampler>, bus: Arc<Bus>, clock: impl Fn() -> u64 + Send + 'static) {
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(TICK_MS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        for (account, samples) in sampler.tick(clock()) {
            for sample in samples {
                bus.publish(account, BusEvent::Sample(sample));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn add(traffic: &Traffic, account: i64, machine: &str, wire_in: u64, wire_out: u64, tunnel_in: u64, tunnel_out: u64) {
        let counters = traffic.entry(account, machine);
        counters.browser_wire_in.fetch_add(wire_in, Ordering::Relaxed);
        counters.browser_wire_out.fetch_add(wire_out, Ordering::Relaxed);
        counters.tunnel_in.fetch_add(tunnel_in, Ordering::Relaxed);
        counters.tunnel_out.fetch_add(tunnel_out, Ordering::Relaxed);
    }

    #[test]
    fn the_first_tick_baselines_and_never_spikes_the_seed() {
        let traffic = Traffic::default();
        // The cumulative seed: a large restored total.
        traffic.seed(7, "m1", [1_000_000, 2_000_000, 0, 0, 3_000_000, 4_000_000]);
        let sampler = Sampler::new(Arc::new(traffic.clone()));
        assert!(sampler.tick(1_000).is_empty(), "the first tick is the baseline, no rate");
        // No new bytes: the next tick is a flat zero, never the cumulative total.
        let out = sampler.tick(2_000);
        assert!(out.is_empty(), "an account without a ring stays silent");
        assert!(sampler.ring(7, None).is_empty());
        // New bytes: the rate is the diff, not the total.
        add(&traffic, 7, "m1", 100, 200, 300, 400);
        let out = sampler.tick(3_000);
        assert_eq!(out.len(), 1);
        let (account, samples) = &out[0];
        assert_eq!(*account, 7);
        assert_eq!(samples.len(), 2, "the aggregate and the machine");
        assert_eq!(samples[0], TrafficSample { machine_id: None, ts_ms: 3_000, rates: [100, 200, 300, 400] });
        assert_eq!(samples[1], TrafficSample { machine_id: Some("m1".to_owned()), ts_ms: 3_000, rates: [100, 200, 300, 400] });
    }

    #[test]
    fn rates_are_per_account_aggregate_and_per_machine() {
        let traffic = Traffic::default();
        // The pairs exist before the baseline (a stream creates its counters at zero).
        traffic.entry(7, "m1");
        traffic.entry(7, "m2");
        traffic.entry(8, "m1");
        let sampler = Sampler::new(Arc::new(traffic.clone()));
        sampler.tick(0);
        add(&traffic, 7, "m1", 10, 20, 30, 40);
        add(&traffic, 7, "m2", 1, 2, 3, 4);
        add(&traffic, 8, "m1", 500, 0, 0, 0);
        let out = sampler.tick(1_000);
        let of = |account: i64| out.iter().find(|(a, _)| *a == account).expect("the account").1.clone();
        let seven = of(7);
        assert_eq!(seven[0].rates, [11, 22, 33, 44], "the aggregate sums the machines");
        assert_eq!(seven.iter().find(|s| s.machine_id.as_deref() == Some("m1")).unwrap().rates, [10, 20, 30, 40]);
        assert_eq!(seven.iter().find(|s| s.machine_id.as_deref() == Some("m2")).unwrap().rates, [1, 2, 3, 4]);
        assert_eq!(of(8)[0].rates, [500, 0, 0, 0], "another account is separate");
        // A delayed tick divides by the real elapsed time.
        add(&traffic, 7, "m1", 200, 0, 0, 0);
        let out = sampler.tick(3_000);
        let seven = out.iter().find(|(a, _)| *a == 7).unwrap().1.clone();
        assert_eq!(seven.iter().find(|s| s.machine_id.as_deref() == Some("m1")).unwrap().rates[0], 100, "200 bytes over 2s");
    }

    #[test]
    fn the_ring_holds_180_points_and_zero_fills_the_idle_ticks() {
        let traffic = Traffic::default();
        traffic.entry(7, "m1");
        let sampler = Sampler::new(Arc::new(traffic.clone()));
        sampler.tick(0);
        add(&traffic, 7, "m1", 1, 0, 0, 0);
        sampler.tick(1_000);
        for i in 2..=200 {
            sampler.tick(i * 1_000);
        }
        let ring = sampler.ring(7, None);
        assert_eq!(ring.len(), RING_POINTS);
        assert_eq!(ring.first().unwrap().ts_ms, 21_000, "the oldest points rolled off");
        assert_eq!(ring.last().unwrap().ts_ms, 200_000);
        assert_eq!(ring.last().unwrap().rates, [0; 4], "an idle tick is the flat zero line");
        assert_eq!(ring[0].rates, [0; 4]);
        // The machine ring rolls the same way.
        assert_eq!(sampler.ring(7, Some("m1")).len(), RING_POINTS);
    }

    #[test]
    fn eviction_is_bounded_by_the_idle_ttl_and_the_caps() {
        let traffic = Traffic::default();
        traffic.entry(7, "m1");
        let sampler = Sampler::new(Arc::new(traffic.clone()));
        sampler.tick(0);
        add(&traffic, 7, "m1", 1, 0, 0, 0);
        sampler.tick(1_000);
        assert_eq!(sampler.account_count(), 1);
        // Idle past the TTL: the ring goes, the samples stop.
        let out = sampler.tick(1_000 + IDLE_TTL_MS + 1);
        assert!(out.is_empty(), "an evicted account publishes nothing");
        assert_eq!(sampler.account_count(), 0);
        assert!(sampler.ring(7, None).is_empty());
        // The account cap: the least recently active goes.
        for account in 0..(MAX_ACCOUNTS as i64 + 5) {
            traffic.entry(account, "m");
        }
        sampler.tick(2_000 + IDLE_TTL_MS);
        for account in 0..(MAX_ACCOUNTS as i64 + 5) {
            add(&traffic, account, "m", 1, 0, 0, 0);
        }
        sampler.tick(3_000 + IDLE_TTL_MS);
        assert!(sampler.account_count() <= MAX_ACCOUNTS, "the account cap holds: {}", sampler.account_count());
        // The machine cap.
        let traffic2 = Traffic::default();
        for m in 0..(MAX_MACHINES_PER_ACCOUNT + 10) {
            traffic2.entry(9, &format!("m{m}"));
        }
        let sampler2 = Sampler::new(Arc::new(traffic2.clone()));
        sampler2.tick(0);
        for m in 0..(MAX_MACHINES_PER_ACCOUNT + 10) {
            add(&traffic2, 9, &format!("m{m}"), 1, 0, 0, 0);
        }
        sampler2.tick(1_000);
        assert!(sampler2.machines(9).len() <= MAX_MACHINES_PER_ACCOUNT);
        // Explicit eviction (an account or machine removed).
        sampler2.evict_machine(9, "m0");
        assert!(sampler2.ring(9, Some("m0")).is_empty());
        sampler2.evict_account(9);
        assert!(sampler2.ring(9, None).is_empty());
        assert_eq!(sampler2.account_count(), 0);
    }

    #[test]
    fn a_new_pair_after_the_baseline_is_baselined_not_spiked() {
        let traffic = Traffic::default();
        traffic.entry(7, "m1");
        let sampler = Sampler::new(Arc::new(traffic.clone()));
        sampler.tick(0);
        add(&traffic, 7, "m1", 5, 0, 0, 0);
        sampler.tick(1_000);
        // A pair appears with a total the baseline never knew (a late seed): no spike.
        traffic.seed(7, "m2", [9_999, 0, 0, 0, 0, 0]);
        let out = sampler.tick(2_000);
        let seven = out.iter().find(|(a, _)| *a == 7).unwrap().1.clone();
        assert!(seven.iter().all(|s| s.machine_id.as_deref() != Some("m2")), "the new pair is baselined this tick");
        assert_eq!(seven[0].rates, [0; 4], "the aggregate does not spike either");
        add(&traffic, 7, "m2", 10, 0, 0, 0);
        let out = sampler.tick(3_000);
        let seven = out.iter().find(|(a, _)| *a == 7).unwrap().1.clone();
        assert_eq!(seven.iter().find(|s| s.machine_id.as_deref() == Some("m2")).unwrap().rates, [10, 0, 0, 0]);
    }

    #[test]
    fn the_published_samples_encode_to_26_bytes() {
        let traffic = Traffic::default();
        traffic.entry(7, "m1");
        let sampler = Sampler::new(Arc::new(traffic.clone()));
        sampler.tick(0);
        add(&traffic, 7, "m1", 123_456, 0, 0, 0);
        let out = sampler.tick(1_000);
        for (_, samples) in out {
            for sample in samples {
                let kind = if sample.machine_id.is_none() { 0 } else { 1 };
                assert_eq!(crate::bus::encode_sample(kind, 1, &sample).len(), 26);
            }
        }
        // A rate beyond u32 saturates instead of wrapping.
        add(&traffic, 7, "m1", u64::MAX / 2, 0, 0, 0);
        let out = sampler.tick(2_000);
        let sample = &out[0].1[0];
        assert_eq!(sample.rates[0], u32::MAX);
    }
}
