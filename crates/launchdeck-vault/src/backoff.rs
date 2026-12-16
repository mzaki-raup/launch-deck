//! The wait after wrong passwords (DESIGN §6.2, docs/specs/vault.md §4.7,
//! Q16): three tries, then 30 s, doubling, capped at 15 minutes. Kept in the
//! agent's memory; it never locks anything out or touches the file.

use std::time::{Duration, Instant};

const FREE_TRIES: u32 = 3;
const FIRST_WAIT: Duration = Duration::from_secs(30);
const MAX_WAIT: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Default)]
pub struct Backoff {
    failures: u32,
    until: Option<Instant>,
}

impl Backoff {
    /// `Err(wait)` while the next try must wait.
    pub fn check(&self, now: Instant) -> Result<(), Duration> {
        match self.until {
            Some(until) if until > now => Err(until - now),
            _ => Ok(()),
        }
    }

    pub fn failed(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        if self.failures >= FREE_TRIES {
            let doublings = (self.failures - FREE_TRIES).min(10);
            let wait = FIRST_WAIT.saturating_mul(1 << doublings).min(MAX_WAIT);
            self.until = Some(now + wait);
        }
    }

    pub fn succeeded(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_free_tries_then_doubling_to_fifteen_minutes() {
        let t0 = Instant::now();
        let mut b = Backoff::default();
        for _ in 0..2 {
            b.failed(t0);
            assert_eq!(b.check(t0), Ok(()));
        }
        let mut waits = Vec::new();
        for _ in 0..8 {
            b.failed(t0);
            waits.push(b.check(t0).expect_err("waits").as_secs());
        }
        assert_eq!(waits, [30, 60, 120, 240, 480, 900, 900, 900]);
        assert_eq!(b.check(t0 + Duration::from_secs(900)), Ok(()));
        b.succeeded();
        b.failed(t0);
        assert_eq!(b.check(t0), Ok(()));
    }
}
