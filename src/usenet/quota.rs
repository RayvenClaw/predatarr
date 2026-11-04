//! A data quota per provider (docs/specs/streaming.md §37): block accounts allow so many gigabytes per
//! period. The counter lives in the fetcher; the hub writes it to the database so a restart keeps it.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use serde::Serialize;

/// From this share of the quota on, a provider stops being a primary: it is asked after the others,
/// the backups included, and only for what they lack.
const NEAR_PERCENT: u64 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Under the line, or no quota.
    Open,
    /// Close to the cap: last resort.
    Near,
    /// At or over the cap: not asked at all until the period ends.
    Spent,
}

/// What a provider's quota is set to, and what it had used when the registry was built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaConfig {
    pub limit_bytes: u64,
    pub period_s: i64,
    pub used_bytes: u64,
    /// Unix seconds the current period began; 0 = not begun.
    pub started: i64,
}

#[derive(Debug)]
pub struct Quota {
    limit: AtomicU64,
    period_s: AtomicI64,
    used: AtomicU64,
    started: AtomicI64,
}

/// A quota as the status shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct QuotaSnapshot {
    pub limit_bytes: u64,
    pub used_bytes: u64,
    pub period_s: i64,
    /// When the period began, Unix seconds.
    pub started: i64,
    /// `open`, `near` or `spent`.
    pub standing: &'static str,
}

impl Quota {
    pub fn new(c: QuotaConfig) -> Self {
        Quota {
            limit: AtomicU64::new(c.limit_bytes),
            period_s: AtomicI64::new(c.period_s.max(1)),
            used: AtomicU64::new(c.used_bytes),
            started: AtomicI64::new(c.started),
        }
    }

    /// Takes a changed limit or period without losing what was counted.
    pub fn reconfigure(&self, limit_bytes: u64, period_s: i64) {
        self.limit.store(limit_bytes, Ordering::Relaxed);
        self.period_s.store(period_s.max(1), Ordering::Relaxed);
    }

    /// Puts back what an earlier counter had.
    pub fn restore(&self, used: u64, started: i64) {
        self.used.store(used, Ordering::Relaxed);
        self.started.store(started, Ordering::Relaxed);
    }

    /// Starts a new period when the old one has run out (and the first one at the first use).
    fn roll(&self, now: i64) {
        let started = self.started.load(Ordering::Relaxed);
        let end = started.saturating_add(self.period_s.load(Ordering::Relaxed));
        if (started == 0 || now >= end)
            && self.started.compare_exchange(started, now.max(1), Ordering::AcqRel, Ordering::Relaxed).is_ok()
        {
            self.used.store(0, Ordering::Relaxed);
        }
    }

    /// Counts `bytes` that came from the provider.
    pub fn add(&self, bytes: usize, now: i64) {
        self.roll(now);
        self.used.fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    pub fn standing(&self, now: i64) -> Standing {
        let limit = self.limit.load(Ordering::Relaxed);
        if limit == 0 {
            return Standing::Open;
        }
        self.roll(now);
        let used = self.used.load(Ordering::Relaxed);
        if used >= limit {
            Standing::Spent
        } else if used.saturating_mul(100) >= limit.saturating_mul(NEAR_PERCENT) {
            Standing::Near
        } else {
            Standing::Open
        }
    }

    pub fn snapshot(&self, now: i64) -> Option<QuotaSnapshot> {
        let limit = self.limit.load(Ordering::Relaxed);
        if limit == 0 {
            return None;
        }
        let standing = match self.standing(now) {
            Standing::Open => "open",
            Standing::Near => "near",
            Standing::Spent => "spent",
        };
        Some(QuotaSnapshot {
            limit_bytes: limit,
            used_bytes: self.used.load(Ordering::Relaxed),
            period_s: self.period_s.load(Ordering::Relaxed),
            started: self.started.load(Ordering::Relaxed),
            standing,
        })
    }

    /// What to store: bytes used and when the period began.
    pub fn usage(&self) -> (u64, i64) {
        (self.used.load(Ordering::Relaxed), self.started.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quota(limit: u64) -> Quota {
        Quota::new(QuotaConfig { limit_bytes: limit, period_s: 100, used_bytes: 0, started: 0 })
    }

    #[test]
    fn no_limit_is_always_open_and_shows_nothing() {
        let q = quota(0);
        q.add(1 << 40, 5);
        assert_eq!(q.standing(5), Standing::Open);
        assert!(q.snapshot(5).is_none());
    }

    #[test]
    fn it_goes_near_at_nine_tenths_and_spent_at_the_limit() {
        let q = quota(1000);
        assert_eq!(q.standing(10), Standing::Open);
        q.add(899, 10);
        assert_eq!(q.standing(10), Standing::Open);
        q.add(1, 10);
        assert_eq!(q.standing(10), Standing::Near);
        q.add(100, 10);
        assert_eq!(q.standing(10), Standing::Spent);
        assert_eq!(q.snapshot(10).map(|s| (s.used_bytes, s.standing)), Some((1000, "spent")));
    }

    #[test]
    fn a_new_period_starts_from_nothing() {
        let q = quota(1000);
        q.add(1000, 10);
        assert_eq!(q.standing(50), Standing::Spent);
        assert_eq!(q.standing(110), Standing::Open, "the period began at 10 and lasts 100 s");
        assert_eq!(q.usage(), (0, 110));
    }

    #[test]
    fn what_was_stored_comes_back_and_a_changed_limit_keeps_the_count() {
        let q = Quota::new(QuotaConfig { limit_bytes: 1000, period_s: 100, used_bytes: 950, started: 20 });
        assert_eq!(q.standing(30), Standing::Near);
        q.reconfigure(2000, 100);
        assert_eq!(q.standing(30), Standing::Open);
        assert_eq!(q.usage(), (950, 20));
    }
}
