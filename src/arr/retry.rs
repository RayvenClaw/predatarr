//! When a decision an *arr could not take at the moment is tried again: the *arr is slow to accept
//! new work while it imports, scans or restarts.

/// Tries in vain before a decision is given up: a bit over three hours with [`delay`].
pub const MAX_ATTEMPTS: i64 = 10;

/// Seconds until the next try, after `attempts` in vain (0: none yet, only waiting for its turn).
pub fn delay(attempts: i64) -> i64 {
    const STEPS: [i64; 9] = [30, 60, 120, 300, 600, 1200, 1800, 3600, 3600];
    let step = usize::try_from(attempts - 1).unwrap_or(0).min(STEPS.len() - 1);
    STEPS[step]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_grows_and_ends_after_some_hours() {
        assert_eq!((delay(0), delay(1), delay(2), delay(50)), (30, 30, 60, 3600));
        let total: i64 = (1..MAX_ATTEMPTS).map(delay).sum();
        assert!((3 * 3600..4 * 3600).contains(&total), "{total}");
    }
}
