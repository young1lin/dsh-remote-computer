//! Per-direction stream credit (contract: "Streams", flow control: each side starts a stream
//! with 1 MiB of credit, the receiver grants more once half is consumed, and a sender never
//! exceeds the credit it has).

use std::fmt;

/// Flow-control accounting for one direction of one stream, used by both ends of that
/// direction (contract: "Streams").
///
/// The sender counts what it may still send: [`Credit::available`] before a `data` frame,
/// [`Credit::consume`] as it sends, [`Credit::grant`] when a `credit` frame arrives. The
/// receiver counts the same window from the other end: [`Credit::consume`] as bytes arrive,
/// and once [`Credit::needs_more`] is true it sends the [`Credit::take_grant`] amount as a
/// `credit` frame, which tops the window back up to the initial credit. Every operation is
/// checked: nothing wraps, and a refused one leaves the counter unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Credit {
    initial: u32,
    available: u64,
}

/// Why a credit operation was refused (contract: "Streams": a sender never exceeds the credit
/// it has).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditError {
    /// More bytes were consumed than were available; the counter is unchanged. On the
    /// receiving end this means the peer exceeded its credit (answer: `close` with `limit`).
    Insufficient { available: u64, requested: u64 },
    /// The grant would overflow the u64 counter; the counter is unchanged.
    Overflow,
}

impl fmt::Display for CreditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CreditError::Insufficient { available, requested } => write!(f, "cannot consume {requested} byte(s) of {available} available"),
            CreditError::Overflow => f.write_str("the grant would overflow the credit counter"),
        }
    }
}

impl std::error::Error for CreditError {}

impl Credit {
    /// A window of `initial` bytes, all available (contract: "Streams": 1 MiB, [`super::DEFAULT_INITIAL_CREDIT`]).
    pub const fn new(initial: u32) -> Credit {
        Credit { initial, available: initial as u64 }
    }

    /// The window size the stream started with.
    pub const fn initial(&self) -> u32 {
        self.initial
    }

    /// The bytes the peer may still send (receiver's view) or this side may still send
    /// (sender's view).
    pub const fn available(&self) -> u64 {
        self.available
    }

    /// The window is at or below half its initial size: the receiver grants now (contract:
    /// "Streams").
    pub const fn needs_more(&self) -> bool {
        self.available <= self.initial as u64 / 2
    }

    /// Marks `bytes` as sent or received.
    pub fn consume(&mut self, bytes: u64) -> Result<(), CreditError> {
        match self.available.checked_sub(bytes) {
            Some(left) => {
                self.available = left;
                Ok(())
            }
            None => Err(CreditError::Insufficient { available: self.available, requested: bytes }),
        }
    }

    /// Adds a grant the peer sent.
    pub fn grant(&mut self, bytes: u32) -> Result<(), CreditError> {
        match self.available.checked_add(bytes as u64) {
            Some(sum) => {
                self.available = sum;
                Ok(())
            }
            None => Err(CreditError::Overflow),
        }
    }

    /// The receiver's move: when [`needs_more`] is true, tops the window back up to
    /// `initial` and returns the amount to send as a `credit` frame; otherwise `None`.
    pub fn take_grant(&mut self) -> Option<u32> {
        if !self.needs_more() {
            return None;
        }
        // needs_more bounds available by initial / 2, so the difference is positive and fits u32.
        let amount = u32::try_from(self.initial as u64 - self.available).ok()?;
        if amount == 0 {
            return None;
        }
        self.available = self.initial as u64;
        Some(amount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_INITIAL_CREDIT;

    const MIB: u64 = 1 << 20;

    #[test]
    fn the_window_starts_full_and_grants_at_half() {
        let mut credit = Credit::new(DEFAULT_INITIAL_CREDIT);
        assert_eq!(credit.initial(), DEFAULT_INITIAL_CREDIT);
        assert_eq!(credit.available(), MIB);
        assert!(!credit.needs_more());
        credit.consume(MIB / 2 - 1).unwrap();
        assert!(!credit.needs_more(), "one byte short of half");
        credit.consume(1).unwrap();
        assert!(credit.needs_more(), "exactly half consumed");
        assert_eq!(credit.take_grant(), Some(DEFAULT_INITIAL_CREDIT / 2));
        assert_eq!(credit.available(), MIB, "topped back up to the initial credit");
        assert_eq!(credit.take_grant(), None, "nothing to grant until half is consumed again");
    }

    #[test]
    fn consuming_more_than_available_is_refused_and_changes_nothing() {
        let mut credit = Credit::new(100);
        assert_eq!(credit.consume(101), Err(CreditError::Insufficient { available: 100, requested: 101 }));
        assert_eq!(credit.available(), 100);
        credit.consume(100).unwrap();
        assert_eq!(credit.available(), 0);
        assert!(credit.needs_more());
        assert_eq!(credit.consume(1), Err(CreditError::Insufficient { available: 0, requested: 1 }));
        assert_eq!(credit.consume(0), Ok(()));
        assert_eq!(credit.available(), 0);
        assert_eq!(CreditError::Insufficient { available: 0, requested: 1 }.to_string(), "cannot consume 1 byte(s) of 0 available");
    }

    #[test]
    fn grants_add_up_and_never_overflow() {
        let mut credit = Credit { initial: 1, available: u64::MAX - 10 };
        assert_eq!(credit.grant(11), Err(CreditError::Overflow));
        assert_eq!(credit.available(), u64::MAX - 10, "unchanged by the refusal");
        credit.grant(10).unwrap();
        assert_eq!(credit.available(), u64::MAX);
        assert_eq!(credit.grant(1), Err(CreditError::Overflow));
        assert_eq!(credit.grant(0), Ok(()));
        assert_eq!(CreditError::Overflow.to_string(), "the grant would overflow the credit counter");
    }

    #[test]
    fn many_small_consumes_add_up_to_one_grant_per_half_window() {
        let mut credit = Credit::new(1000);
        let mut grants = Vec::new();
        for _ in 0..2500 {
            credit.consume(1).unwrap();
            if let Some(amount) = credit.take_grant() {
                grants.push(amount);
            }
        }
        assert_eq!(grants, [500, 500, 500, 500, 500]);
        assert_eq!(credit.available(), 1000, "the last grant topped the window up again");
    }

    #[test]
    fn odd_and_zero_windows_do_not_wrap() {
        let mut odd = Credit::new(5);
        odd.consume(3).unwrap();
        assert!(odd.needs_more(), "2 <= 5 / 2");
        assert_eq!(odd.take_grant(), Some(3));
        assert_eq!(odd.available(), 5);
        odd.consume(2).unwrap();
        assert!(!odd.needs_more(), "3 > 5 / 2");
        assert_eq!(odd.take_grant(), None);
        let mut zero = Credit::new(0);
        assert!(zero.needs_more());
        assert_eq!(zero.take_grant(), None, "an empty window has nothing to grant");
        assert_eq!(zero.consume(1), Err(CreditError::Insufficient { available: 0, requested: 1 }));
        zero.grant(5).unwrap();
        assert_eq!(zero.available(), 5);
        assert!(!zero.needs_more());
        assert_eq!(Credit::new(1).initial(), 1);
    }
}
