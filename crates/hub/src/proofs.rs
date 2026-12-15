//! The fresh proof of a second factor (the owner's design review of 2026-12-03 20:05, refined
//! at 20:45; the rule of 20:37 adds device removal): some actions - opening a machine, removing
//! a device - ask the signed-in session to prove a second factor again, from the same IP,
//! shortly before. [`crate::accounts::Accounts::totp_prove`] and
//! [`crate::accounts::Accounts::prove_with_passkey`] verify the factor (an authenticator code or
//! a passkey assertion); this module keeps what each session proved, in memory only (a Hub
//! restart asks every browser again), by session hash:
//!
//! - a remembered proof (`remember: true`, opt-in): ten minutes, every gated action of the
//!   session from the IP that proved; whoami reports it as `rememberedProofUntil`.
//! - a single-use proof (the default): sixty seconds, and the next gated action spends it -
//!   whether that action then succeeds or is refused. Fail closed: two requests racing on one
//!   proof must not both pass, and a refused action is not a reason to hand the proof back.
//! - the proof a sign-in gave (owner decision of 2026-12-15): a sign-in that verified a second
//!   factor - the authenticator code of a password sign-in, or a passkey - proves it for the new
//!   session from the sign-in's IP. It opens one machine within sixty seconds and covers nothing
//!   else: the code the sign-in took cannot be entered again (the step is spent), so without it
//!   the first Open after a sign-in waited for the authenticator's next code.
//!
//! A gated action takes a remembered or a single-use proof, except the actions that change the
//! account's factors or invite one (Q1 of the 2026-12-04 flow review): they take a single-use proof
//! only ([`Proofs::spend_single_use`]), so a remembered window never covers handing out a factor.
//! Opening a machine takes the sign-in's proof as well ([`Proofs::accepts_opening`]); no other
//! action does. A session's record carries the IP of its latest proof. The table is bounded ([`MAX_PROOFS`]
//! sessions; expired entries go first).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// How long a remembered proof covers every gated action of the session.
pub const REMEMBERED_WINDOW_MS: u64 = 10 * 60_000;
/// How long a single-use proof waits for the action that spends it.
pub const SINGLE_USE_WINDOW_MS: u64 = 60_000;
/// How long the proof a sign-in gave waits for the Open that spends it: the single-use window.
pub const SIGN_IN_WINDOW_MS: u64 = SINGLE_USE_WINDOW_MS;
/// Sessions with a proof kept at most (expired ones go first, then the earliest to lapse).
const MAX_PROOFS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Proof {
    ip: IpAddr,
    /// When the remembered proof ends; `None` while none is live.
    remembered_until: Option<u64>,
    /// When the single-use proof lapses, or `None` once it was spent or none is live.
    single_until: Option<u64>,
    /// When the proof the sign-in gave lapses, or `None` once an Open spent it or none is live.
    sign_in_until: Option<u64>,
}

impl Proof {
    fn new(ip: IpAddr) -> Self {
        Proof { ip, remembered_until: None, single_until: None, sign_in_until: None }
    }

    fn live(&self, now_ms: u64) -> bool {
        [self.remembered_until, self.single_until, self.sign_in_until].into_iter().flatten().any(|until| until > now_ms)
    }

    /// The latest end of what the record holds (`None` when it holds nothing).
    fn ends(&self) -> Option<u64> {
        [self.remembered_until, self.single_until, self.sign_in_until].into_iter().flatten().max()
    }
}

/// Spend the proof `slot` holds when it is live at `now_ms`: `true` once, then `None`.
fn spend(slot: &mut Option<u64>, now_ms: u64) -> bool {
    match *slot {
        Some(until) if until > now_ms => {
            *slot = None;
            true
        }
        _ => false,
    }
}

/// The fresh proofs of signed-in sessions, by session hash.
#[derive(Default)]
pub struct Proofs {
    entries: Mutex<HashMap<[u8; 32], Proof>>,
}

impl Proofs {
    fn lock(&self) -> MutexGuard<'_, HashMap<[u8; 32], Proof>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The session `hash` proved a second factor from `ip` at `now_ms`: remembered when
    /// `remember`, single-use otherwise. Answers when this proof ends or lapses.
    pub fn record(&self, hash: &[u8; 32], ip: IpAddr, now_ms: u64, remember: bool) -> u64 {
        let until = now_ms + if remember { REMEMBERED_WINDOW_MS } else { SINGLE_USE_WINDOW_MS };
        let mut entries = self.lock();
        self.prune(&mut entries, now_ms);
        let proof = entries.entry(*hash).or_insert(Proof::new(ip));
        proof.ip = ip;
        if remember {
            proof.remembered_until = Some(until);
        } else {
            proof.single_until = Some(until);
        }
        until
    }

    /// The new session `hash` signed in from `ip` at `now_ms` with a second factor (an
    /// authenticator code or a passkey): that sign-in is its proof for one Open within
    /// [`SIGN_IN_WINDOW_MS`], and for nothing else. Answers when it lapses.
    pub fn record_sign_in(&self, hash: &[u8; 32], ip: IpAddr, now_ms: u64) -> u64 {
        let until = now_ms + SIGN_IN_WINDOW_MS;
        let mut entries = self.lock();
        self.prune(&mut entries, now_ms);
        let proof = entries.entry(*hash).or_insert(Proof::new(ip));
        proof.ip = ip;
        proof.sign_in_until = Some(until);
        until
    }

    /// Whether opening a machine would pass for the session `hash` from `ip` at `now_ms`, taken
    /// by nothing: the web client's ask before the navigation it follows with. Any live proof
    /// answers, the sign-in's included.
    pub fn live_for_opening(&self, hash: &[u8; 32], ip: IpAddr, now_ms: u64) -> bool {
        self.lock().get(hash).is_some_and(|proof| proof.ip == ip && proof.live(now_ms))
    }

    /// Whether the navigation that opens a machine may proceed for the session `hash` from `ip`
    /// at `now_ms`. A remembered proof is taken without being spent; otherwise a single-use proof
    /// is spent here, and only without one the sign-in's. With both live, the one the person gave
    /// for this Open goes, and what is left opens one machine at most: a single-use proof left
    /// behind would cover a factor change or an invitation instead.
    pub fn accepts_opening(&self, hash: &[u8; 32], ip: IpAddr, now_ms: u64) -> bool {
        let mut entries = self.lock();
        let Some(proof) = entries.get_mut(hash).filter(|proof| proof.ip == ip) else { return false };
        if proof.remembered_until.is_some_and(|until| until > now_ms) {
            return true;
        }
        spend(&mut proof.single_until, now_ms) || spend(&mut proof.sign_in_until, now_ms)
    }

    /// Whether a gated action other than opening a machine may proceed for the session `hash`
    /// from `ip` at `now_ms`. A remembered proof is taken without being spent; a single-use one
    /// is spent here; the sign-in's proof is neither taken nor touched.
    pub fn accepts(&self, hash: &[u8; 32], ip: IpAddr, now_ms: u64) -> bool {
        let mut entries = self.lock();
        let Some(proof) = entries.get_mut(hash).filter(|proof| proof.ip == ip) else { return false };
        if proof.remembered_until.is_some_and(|until| until > now_ms) {
            return true;
        }
        spend(&mut proof.single_until, now_ms)
    }

    /// Whether an action that takes a single-use proof only may proceed for the session `hash`
    /// from `ip` at `now_ms`: a live single-use proof is spent here; a remembered one and the
    /// sign-in's are neither taken nor touched.
    pub fn spend_single_use(&self, hash: &[u8; 32], ip: IpAddr, now_ms: u64) -> bool {
        let mut entries = self.lock();
        let Some(proof) = entries.get_mut(hash).filter(|proof| proof.ip == ip) else { return false };
        spend(&mut proof.single_until, now_ms)
    }

    /// When the remembered proof of the session `hash` ends, while one is live from `ip` at
    /// `now_ms`; `None` without one (never, ended, or proved from another IP).
    pub fn remembered_until(&self, hash: &[u8; 32], ip: IpAddr, now_ms: u64) -> Option<u64> {
        self.lock().get(hash).filter(|proof| proof.ip == ip).and_then(|proof| proof.remembered_until).filter(|until| *until > now_ms)
    }

    /// When the proof the sign-in of the session `hash` gave lapses, while it is live and unspent
    /// from `ip` at `now_ms`; `None` otherwise (none given, spent by an Open, lapsed, or another IP).
    pub fn sign_in_until(&self, hash: &[u8; 32], ip: IpAddr, now_ms: u64) -> Option<u64> {
        self.lock().get(hash).filter(|proof| proof.ip == ip).and_then(|proof| proof.sign_in_until).filter(|until| *until > now_ms)
    }

    /// Drop what ended, then the earliest to end beyond the cap.
    fn prune(&self, entries: &mut HashMap<[u8; 32], Proof>, now_ms: u64) {
        entries.retain(|_, proof| proof.live(now_ms));
        while entries.len() >= MAX_PROOFS {
            let earliest = entries.iter().min_by_key(|(_, proof)| proof.ends().unwrap_or(0)).map(|(hash, _)| *hash);
            match earliest {
                Some(hash) => {
                    entries.remove(&hash);
                }
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [u8; 32] = [1; 32];
    const HOME: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));
    const ELSEWHERE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 2));

    /// A single-use proof opens one action and is gone; it lapses after sixty seconds.
    #[test]
    fn a_single_use_proof_is_spent_by_the_first_action_and_lapses_after_sixty_seconds() {
        let proofs = Proofs::default();
        let t = 1_700_000_000_000;
        assert!(!proofs.accepts(&A, HOME, t), "nothing proved");
        assert_eq!(proofs.record(&A, HOME, t, false), t + SINGLE_USE_WINDOW_MS);
        assert_eq!(proofs.remembered_until(&A, HOME, t), None, "whoami reports a single-use proof to no one");
        assert!(proofs.accepts(&A, HOME, t), "the first gated action takes it");
        assert!(!proofs.accepts(&A, HOME, t), "and it is gone");
        proofs.record(&A, HOME, t, false);
        assert!(proofs.accepts(&A, HOME, t + SINGLE_USE_WINDOW_MS - 1), "live to the last millisecond");
        proofs.record(&A, HOME, t, false);
        assert!(!proofs.accepts(&A, HOME, t + SINGLE_USE_WINDOW_MS), "lapsed after sixty seconds");
    }

    /// A remembered proof covers every action for ten minutes, from its IP only.
    #[test]
    fn a_remembered_proof_covers_every_action_for_ten_minutes_from_its_ip() {
        let proofs = Proofs::default();
        let t = 1_700_000_000_000;
        assert_eq!(proofs.record(&A, HOME, t, true), t + REMEMBERED_WINDOW_MS);
        assert_eq!(proofs.remembered_until(&A, HOME, t), Some(t + REMEMBERED_WINDOW_MS));
        assert!(!proofs.accepts(&A, ELSEWHERE, t), "another IP has no proof");
        for n in 1..5 {
            assert!(proofs.accepts(&A, HOME, t + n), "action {n}");
        }
        assert_eq!(proofs.remembered_until(&A, HOME, t + REMEMBERED_WINDOW_MS - 1), Some(t + REMEMBERED_WINDOW_MS));
        assert!(!proofs.accepts(&A, HOME, t + REMEMBERED_WINDOW_MS), "ten minutes later");
        assert_eq!(proofs.remembered_until(&A, HOME, t + REMEMBERED_WINDOW_MS), None);
    }

    /// A later proof moves the record to its IP; a single-use proof spent under a remembered one
    /// leaves the remembered one intact; an expired entry is dropped by the next record.
    #[test]
    fn a_new_proof_moves_the_record_and_the_spent_one_leaves_the_remembered_one() {
        let proofs = Proofs::default();
        let t = 1_700_000_000_000;
        proofs.record(&A, HOME, t, true);
        proofs.record(&A, ELSEWHERE, t, false);
        assert!(!proofs.accepts(&A, HOME, t), "the record moved to the latest proof's IP");
        assert!(proofs.accepts(&A, ELSEWHERE, t), "the remembered one answers first and is not spent");
        assert!(proofs.accepts(&A, ELSEWHERE, t), "again");
        assert!(proofs.remembered_until(&A, ELSEWHERE, t).is_some());
        assert!(proofs.lock().get(&A).is_some_and(|proof| proof.single_until.is_some()), "the single-use one waits");
        assert!(proofs.lock().get(&A).is_some_and(|proof| proof.remembered_until.is_some()));
    }

    /// A factor change takes a single-use proof only: a remembered one does not cover it and is
    /// left as it was; the single-use one is spent once, from its IP only.
    #[test]
    fn a_factor_change_takes_a_single_use_proof_only() {
        let proofs = Proofs::default();
        let t = 1_700_000_000_000;
        proofs.record(&A, HOME, t, true);
        assert!(!proofs.spend_single_use(&A, HOME, t), "a remembered proof does not cover it");
        assert_eq!(proofs.remembered_until(&A, HOME, t), Some(t + REMEMBERED_WINDOW_MS), "and is left as it was");
        proofs.record(&A, HOME, t, false);
        assert!(!proofs.spend_single_use(&A, ELSEWHERE, t), "another IP has no proof");
        assert!(proofs.spend_single_use(&A, HOME, t), "the single-use proof");
        assert!(!proofs.spend_single_use(&A, HOME, t), "spent");
        assert!(proofs.accepts(&A, HOME, t), "the remembered one still covers the other gated actions");
        proofs.record(&A, HOME, t, false);
        assert!(!proofs.spend_single_use(&A, HOME, t + SINGLE_USE_WINDOW_MS), "lapsed after sixty seconds");
    }

    /// The proof a sign-in gave opens one machine from its IP within sixty seconds and covers no
    /// other gated action; a remembered proof answers before it, and a single-use one is spent
    /// before it, so no proof broader than one Open is left behind.
    #[test]
    fn the_sign_in_s_proof_opens_one_machine_and_covers_nothing_else() {
        let proofs = Proofs::default();
        let t = 1_700_000_000_000;
        assert_eq!(proofs.record_sign_in(&A, HOME, t), t + SIGN_IN_WINDOW_MS);
        assert_eq!(proofs.sign_in_until(&A, HOME, t), Some(t + SIGN_IN_WINDOW_MS));
        assert_eq!(proofs.remembered_until(&A, HOME, t), None, "it is no remembered proof");
        assert!(!proofs.accepts(&A, HOME, t), "a revoke or a renewal is not covered");
        assert!(!proofs.spend_single_use(&A, HOME, t), "nor a factor change");
        assert!(!proofs.live_for_opening(&A, ELSEWHERE, t) && !proofs.accepts_opening(&A, ELSEWHERE, t), "another IP has no proof");
        assert_eq!(proofs.sign_in_until(&A, ELSEWHERE, t), None);
        assert!(proofs.live_for_opening(&A, HOME, t), "the ask sees it");
        assert!(proofs.live_for_opening(&A, HOME, t), "and takes nothing");
        assert!(proofs.accepts_opening(&A, HOME, t), "the Open takes it");
        assert_eq!(proofs.sign_in_until(&A, HOME, t), None, "spent");
        assert!(!proofs.live_for_opening(&A, HOME, t) && !proofs.accepts_opening(&A, HOME, t), "one Open only");
        proofs.record_sign_in(&A, HOME, t);
        assert!(proofs.accepts_opening(&A, HOME, t + SIGN_IN_WINDOW_MS - 1), "live to the last millisecond");
        proofs.record_sign_in(&A, HOME, t);
        assert!(!proofs.live_for_opening(&A, HOME, t + SIGN_IN_WINDOW_MS), "lapsed after sixty seconds");
        assert!(!proofs.accepts_opening(&A, HOME, t + SIGN_IN_WINDOW_MS));
        assert_eq!(proofs.sign_in_until(&A, HOME, t + SIGN_IN_WINDOW_MS), None);
        // Beside a single-use proof that one goes first and the sign-in's is left, which opens one
        // machine and covers no factor change; beside a remembered one neither is spent.
        proofs.record_sign_in(&A, HOME, t);
        proofs.record(&A, HOME, t, false);
        assert!(proofs.accepts_opening(&A, HOME, t));
        assert!(!proofs.spend_single_use(&A, HOME, t), "the single-use proof went first: no factor change is left covered");
        assert_eq!(proofs.sign_in_until(&A, HOME, t), Some(t + SIGN_IN_WINDOW_MS), "the sign-in's is left");
        assert!(proofs.accepts_opening(&A, HOME, t), "for one more Open");
        assert!(!proofs.accepts_opening(&A, HOME, t), "and no further");
        proofs.record_sign_in(&A, HOME, t);
        proofs.record(&A, HOME, t, true);
        assert!(proofs.accepts_opening(&A, HOME, t));
        assert!(proofs.sign_in_until(&A, HOME, t).is_some(), "a remembered proof answers first and spends nothing");
    }
}
