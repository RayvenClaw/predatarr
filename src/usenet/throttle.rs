//! A bandwidth cap (docs/specs/streaming.md §36): a token bucket in its generic-cell-rate form. Off
//! (rate 0) it costs one atomic load; on, one short lock per article or chunk. The cap can change
//! while it runs, and a caller that is over it sleeps instead of blocking a thread.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::time::Instant;

/// What may pass at once before the cap bites: one second's worth.
const BURST: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Throttle {
    /// Bytes per second; 0 = no cap.
    rate: AtomicU64,
    /// When the bytes admitted so far will have passed at the capped rate.
    tat: Mutex<Option<Instant>>,
}

impl Throttle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the cap in bytes per second; 0 removes it.
    pub fn set_rate(&self, bytes_per_second: u64) {
        self.rate.store(bytes_per_second, Ordering::Relaxed);
        if bytes_per_second == 0 {
            *self.tat.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
    }

    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }

    /// How long a caller wanting to pass `bytes` now must wait.
    fn debt(&self, bytes: usize) -> Duration {
        let rate = self.rate.load(Ordering::Relaxed);
        if rate == 0 || bytes == 0 {
            return Duration::ZERO;
        }
        let nanos = u128::from(u64::try_from(bytes).unwrap_or(u64::MAX))
            .saturating_mul(1_000_000_000)
            .checked_div(u128::from(rate))
            .unwrap_or(0);
        let cost = Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX));
        let now = Instant::now();
        let mut tat = self.tat.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let base = tat.filter(|t| *t > now).unwrap_or(now);
        let next = base.checked_add(cost).unwrap_or(base);
        *tat = Some(next);
        next.saturating_duration_since(now.checked_add(BURST).unwrap_or(now))
    }

    /// Returns when `bytes` may go on.
    pub async fn take(&self, bytes: usize) {
        let wait = self.debt(bytes);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `debt` reads the clock, so what it answers is the exact amount less the little time that passed.
    fn near(got: Duration, want: Duration) -> bool {
        got <= want && want.saturating_sub(got) < Duration::from_millis(100)
    }

    #[test]
    fn off_it_never_waits() {
        let t = Throttle::new();
        assert_eq!(t.debt(usize::MAX), Duration::ZERO);
    }

    #[test]
    fn a_second_of_burst_passes_then_the_rate_holds() {
        let t = Throttle::new();
        t.set_rate(1000);
        assert_eq!(t.debt(1000), Duration::ZERO, "inside the burst");
        assert!(near(t.debt(1000), Duration::from_secs(1)), "the next second's bytes wait for it");
        assert!(near(t.debt(3000), Duration::from_secs(4)), "4000 bytes in all, with a second of burst");
    }

    #[test]
    fn lifting_the_cap_ends_the_debt() {
        let t = Throttle::new();
        t.set_rate(10);
        assert_eq!(t.debt(10), Duration::ZERO);
        assert!(t.debt(1000) > Duration::from_secs(90));
        t.set_rate(0);
        assert_eq!(t.debt(1_000_000), Duration::ZERO);
        assert_eq!(t.rate(), 0);
        // Capped again, it starts from nothing owed.
        t.set_rate(1000);
        assert_eq!(t.debt(1000), Duration::ZERO);
    }

    #[tokio::test]
    async fn take_sleeps_for_the_debt() {
        let t = Throttle::new();
        t.set_rate(10_000);
        t.take(10_000).await;
        let start = std::time::Instant::now();
        t.take(3_000).await;
        // 13 000 bytes at 10 000 per second with a second of burst: 0.3 s.
        assert!(start.elapsed() >= Duration::from_millis(250), "{:?}", start.elapsed());
    }
}
