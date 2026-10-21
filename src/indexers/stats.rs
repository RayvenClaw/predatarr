//! Indexer statistics (docs/specs/indexer-proxy.md §8.3): how an upstream call is recorded, and
//! the summaries the statistics page shows. Pure; the rows live in `indexer_call`.

use std::collections::BTreeMap;
use std::time::Duration;

use super::upstream::FetchError;
use crate::db::indexers::CallRow;

/// Upper bounds (ms, inclusive) of the latency buckets; one more bucket holds everything slower.
pub const BOUNDS_MS: [i64; 16] =
    [50, 100, 200, 300, 500, 750, 1000, 1500, 2000, 3000, 5000, 7500, 10_000, 15_000, 20_000, 30_000];
const BUCKETS: usize = BOUNDS_MS.len() + 1;

/// The kinds of call that are searches (a release file download is `grab`).
pub const QUERY_KINDS: [&str; 3] = ["caps", "rss", "search"];

/// Milliseconds of a duration, saturating.
pub fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

pub fn bucket_of(ms: i64) -> i64 {
    BOUNDS_MS.iter().position(|b| ms <= *b).unwrap_or(BOUNDS_MS.len()) as i64
}

/// What a failed call is recorded as. A timeout is told apart from a refused connection here
/// (both are `indexer_unreachable` toward the API): a slow indexer and a down one need different fixes.
pub fn outcome_of(e: &FetchError) -> &'static str {
    match e {
        FetchError::Timeout => "timeout",
        e => e.code(),
    }
}

/// A latency histogram. Percentiles are estimated inside the bucket they fall in.
#[derive(Debug, Clone, Default)]
pub struct Hist {
    counts: [i64; BUCKETS],
    pub calls: i64,
    ms_sum: i64,
    ms_max: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Latency {
    pub avg_ms: Option<i64>,
    pub p50_ms: Option<i64>,
    pub p95_ms: Option<i64>,
    pub max_ms: Option<i64>,
}

impl Hist {
    pub fn add(&mut self, bucket: i64, calls: i64, ms_sum: i64, ms_max: i64) {
        let b = bucket.clamp(0, BUCKETS as i64 - 1) as usize;
        let calls = calls.max(0);
        self.counts[b] += calls;
        self.calls += calls;
        self.ms_sum = self.ms_sum.saturating_add(ms_sum.max(0));
        self.ms_max = self.ms_max.max(ms_max);
    }

    pub fn merge(&mut self, other: &Hist) {
        for (a, b) in self.counts.iter_mut().zip(other.counts) {
            *a += b;
        }
        self.calls += other.calls;
        self.ms_sum = self.ms_sum.saturating_add(other.ms_sum);
        self.ms_max = self.ms_max.max(other.ms_max);
    }

    /// The value below which a share `q` (0–1) of the calls fall, by linear interpolation within
    /// its bucket, never above the slowest call seen.
    pub fn quantile(&self, q: f64) -> Option<i64> {
        if self.calls == 0 {
            return None;
        }
        let rank = q.clamp(0.0, 1.0) * self.calls as f64;
        let mut seen = 0i64;
        for (i, &n) in self.counts.iter().enumerate() {
            if n == 0 {
                continue;
            }
            if (seen + n) as f64 >= rank {
                let lo = if i == 0 { 0 } else { BOUNDS_MS[i - 1] };
                let hi = BOUNDS_MS.get(i).copied().unwrap_or(self.ms_max).max(lo);
                let frac = ((rank - seen as f64) / n as f64).clamp(0.0, 1.0);
                let v = lo as f64 + (hi - lo) as f64 * frac;
                return Some((v.round() as i64).min(self.ms_max));
            }
            seen += n;
        }
        Some(self.ms_max)
    }

    pub fn summary(&self) -> Latency {
        if self.calls == 0 {
            return Latency::default();
        }
        Latency {
            avg_ms: Some((self.ms_sum as f64 / self.calls as f64).round() as i64),
            p50_ms: self.quantile(0.5),
            p95_ms: self.quantile(0.95),
            max_ms: Some(self.ms_max),
        }
    }
}

/// Calls of one kind: the latency of the ones that worked, and how many failed.
#[derive(Debug, Clone, Default)]
pub struct KindCalls {
    pub ok: Hist,
    pub failed: i64,
}

/// One day of searches (caps, RSS and searches; grabs are counted apart).
#[derive(Debug, Clone, Default)]
pub struct DayCalls {
    pub ok: Hist,
    pub failed: i64,
}

/// Everything `indexer_call` knows about one indexer over a range.
#[derive(Debug, Clone, Default)]
pub struct IndexerCalls {
    /// Successful searches, every query kind together.
    pub queries: Hist,
    pub queries_failed: i64,
    pub by_kind: BTreeMap<&'static str, KindCalls>,
    /// Failed calls (searches and grabs) by outcome code.
    pub errors: BTreeMap<String, i64>,
    pub by_day: BTreeMap<i64, DayCalls>,
    /// Releases in successful RSS and search answers, over `answers` of them, `empty` of which had none.
    pub results: i64,
    pub answers: i64,
    pub empty: i64,
}

fn known_kind(kind: &str) -> Option<&'static str> {
    QUERY_KINDS.into_iter().chain(["grab"]).find(|k| *k == kind)
}

/// Group stored rows by indexer.
pub fn summarize(rows: &[CallRow]) -> BTreeMap<i64, IndexerCalls> {
    let mut out: BTreeMap<i64, IndexerCalls> = BTreeMap::new();
    for r in rows {
        let Some(kind) = known_kind(&r.kind) else { continue };
        let ix = out.entry(r.indexer_id).or_default();
        let is_query = kind != "grab";
        let k = ix.by_kind.entry(kind).or_default();
        if r.outcome == "ok" {
            k.ok.add(r.bucket, r.calls, r.ms_sum, r.ms_max);
            if is_query {
                ix.queries.add(r.bucket, r.calls, r.ms_sum, r.ms_max);
                ix.by_day.entry(r.day).or_default().ok.add(r.bucket, r.calls, r.ms_sum, r.ms_max);
            }
            if kind == "rss" || kind == "search" {
                ix.results += r.results;
                ix.answers += r.calls;
                ix.empty += r.empty;
            }
        } else {
            k.failed += r.calls;
            *ix.errors.entry(r.outcome.clone()).or_default() += r.calls;
            if is_query {
                ix.queries_failed += r.calls;
                ix.by_day.entry(r.day).or_default().failed += r.calls;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, outcome: &str, ms: i64, calls: i64) -> CallRow {
        CallRow {
            indexer_id: 1,
            day: 100,
            kind: kind.to_owned(),
            outcome: outcome.to_owned(),
            bucket: bucket_of(ms),
            calls,
            ms_sum: ms * calls,
            ms_max: ms,
            results: if outcome == "ok" { 3 * calls } else { 0 },
            empty: 0,
        }
    }

    #[test]
    fn buckets_are_inclusive_upper_bounds() {
        assert_eq!(bucket_of(0), 0);
        assert_eq!(bucket_of(50), 0);
        assert_eq!(bucket_of(51), 1);
        assert_eq!(bucket_of(30_000), 15);
        assert_eq!(bucket_of(90_000), 16);
        assert_eq!(millis(Duration::from_micros(1_999)), 1);
    }

    #[test]
    fn a_timeout_is_told_apart_from_an_unreachable_indexer() {
        assert_eq!(outcome_of(&FetchError::Timeout), "timeout");
        assert_eq!(outcome_of(&FetchError::Unreachable), "indexer_unreachable");
        assert_eq!(outcome_of(&FetchError::Status(502)), "indexer_error");
    }

    #[test]
    fn an_empty_histogram_has_no_numbers() {
        assert_eq!(Hist::default().summary(), Latency::default());
    }

    #[test]
    fn percentiles_fall_in_the_right_bucket_and_never_pass_the_slowest_call() {
        let mut h = Hist::default();
        // 90 calls at 80 ms (bucket 50–100), 10 at 4 s (bucket 3–5 s).
        h.add(bucket_of(80), 90, 80 * 90, 80);
        h.add(bucket_of(4000), 10, 4000 * 10, 4000);
        let s = h.summary();
        assert_eq!(s.avg_ms, Some(472));
        let p50 = s.p50_ms.unwrap();
        assert!((50..=100).contains(&p50), "{p50}");
        let p95 = s.p95_ms.unwrap();
        assert!((3000..=4000).contains(&p95), "{p95}");
        assert_eq!(s.max_ms, Some(4000));
        // Past the last bound the slowest call closes the bucket.
        let mut slow = Hist::default();
        slow.add(bucket_of(45_000), 1, 45_000, 45_000);
        let p95 = slow.summary().p95_ms.unwrap();
        assert!((30_000..=45_000).contains(&p95), "{p95}");
    }

    #[test]
    fn summarize_splits_kinds_errors_days_and_results() {
        let mut rows = vec![
            row("search", "ok", 200, 4),
            row("rss", "ok", 100, 2),
            row("search", "timeout", 25_000, 1),
            row("grab", "ok", 900, 1),
            row("grab", "indexer_error", 300, 2),
            row("bogus", "ok", 1, 1),
        ];
        rows[1].empty = 1;
        let all = summarize(&rows);
        let ix = &all[&1];
        assert_eq!((ix.queries.calls, ix.queries_failed), (6, 1));
        assert_eq!(ix.by_kind["grab"].ok.calls, 1);
        assert_eq!(ix.by_kind["grab"].failed, 2);
        assert_eq!(ix.errors["timeout"], 1);
        assert_eq!(ix.errors["indexer_error"], 2);
        assert_eq!((ix.results, ix.answers, ix.empty), (18, 6, 1));
        assert_eq!(ix.by_day[&100].ok.calls, 6, "grabs are not searches");
        assert_eq!(ix.by_day[&100].failed, 1);
        assert!(!ix.by_kind.contains_key("bogus"));
    }
}
