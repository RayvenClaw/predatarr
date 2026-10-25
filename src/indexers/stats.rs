//! Indexer statistics (docs/specs/indexer-proxy.md §8.3): how an upstream call is recorded, and
//! the summaries the statistics page shows, including the estimate of each indexer's 24-hour
//! limits, and the same for predatarr's own answers to the *arr (§8.4). Pure; the rows live in
//! `indexer_call`, `indexer_call_hour` and `proxy_answer`.

use std::collections::BTreeMap;
use std::time::Duration;

use super::upstream::FetchError;
use crate::db::indexers::{AnswerRow, CallRow};

/// Upper bounds (ms, inclusive) of the latency buckets; one more bucket holds everything slower.
pub const BOUNDS_MS: [i64; 16] =
    [50, 100, 200, 300, 500, 750, 1000, 1500, 2000, 3000, 5000, 7500, 10_000, 15_000, 20_000, 30_000];
const BUCKETS: usize = BOUNDS_MS.len() + 1;

/// The kinds of call that are searches (a release file download is `grab`).
pub const QUERY_KINDS: [&str; 3] = ["caps", "rss", "search"];

/// The outcome of a call the indexer refused because a limit was reached (`FetchError::RateLimited`).
pub const LIMITED: &str = "indexer_rate_limited";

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

/// One day (or hour) of searches (caps, RSS and searches), and the grabs counted apart.
#[derive(Debug, Clone, Default)]
pub struct PeriodCalls {
    pub ok: Hist,
    pub failed: i64,
    /// Grab calls, whatever their outcome.
    pub grabs: i64,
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
    /// By the rows' period: a day, or an hour for hourly rows.
    pub by_period: BTreeMap<i64, PeriodCalls>,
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
        if !is_query {
            ix.by_period.entry(r.period).or_default().grabs += r.calls;
        }
        let k = ix.by_kind.entry(kind).or_default();
        if r.outcome == "ok" {
            k.ok.add(r.bucket, r.calls, r.ms_sum, r.ms_max);
            if is_query {
                ix.queries.add(r.bucket, r.calls, r.ms_sum, r.ms_max);
                ix.by_period.entry(r.period).or_default().ok.add(r.bucket, r.calls, r.ms_sum, r.ms_max);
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
                ix.by_period.entry(r.period).or_default().failed += r.calls;
            }
        }
    }
    out
}

/// What the hourly calls say about one of an indexer's 24-hour limits (searches or downloads).
/// Each time the indexer said a limit was reached, the calls predatarr made in the 24 hours up to
/// that hour are about what the limit allows. Other users of the same API key, a limit that resets
/// at midnight rather than rolling, and hourly granularity all blur it, so it is an estimate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LimitEstimate {
    /// Times the indexer said the limit was reached; a run of consecutive limited hours is once.
    pub hits: i64,
    /// The median, fewest and most calls in the 24 hours up to each hit whose 24 hours lie in the data.
    pub estimate: Option<i64>,
    pub low: Option<i64>,
    pub high: Option<i64>,
    /// The hour of the latest hit.
    pub last_hit_hour: Option<i64>,
    /// The most calls in any 24 hours; never limited, the limit is at least this.
    pub peak_24h: i64,
}

/// Both 24-hour limits of one indexer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    pub searches: LimitEstimate,
    pub downloads: LimitEstimate,
}

/// Estimate every indexer's limits from hourly rows that start at `from_hour`.
pub fn limits(rows: &[CallRow], from_hour: i64) -> BTreeMap<i64, Limits> {
    // indexer → (searches, downloads), each hour → (calls that counted, calls refused at the limit).
    type Hours = BTreeMap<i64, (i64, i64)>;
    let mut by: BTreeMap<i64, (Hours, Hours)> = BTreeMap::new();
    for r in rows {
        let Some(kind) = known_kind(&r.kind) else { continue };
        let ix = by.entry(r.indexer_id).or_default();
        let hours = if kind == "grab" { &mut ix.1 } else { &mut ix.0 };
        let h = hours.entry(r.period).or_default();
        if r.outcome == LIMITED {
            h.1 += r.calls;
        } else {
            h.0 += r.calls;
        }
    }
    by.into_iter()
        .map(|(id, (s, d))| (id, Limits { searches: estimate(&s, from_hour), downloads: estimate(&d, from_hour) }))
        .collect()
}

fn estimate(hours: &BTreeMap<i64, (i64, i64)>, from_hour: i64) -> LimitEstimate {
    let window = |h: i64| hours.range(h - 23..=h).map(|(_, (n, _))| n).sum::<i64>();
    let limited = |h: i64| hours.get(&h).is_some_and(|(_, l)| *l > 0);
    let mut out = LimitEstimate::default();
    let mut at_hits = Vec::new();
    for (&h, &(_, l)) in hours {
        out.peak_24h = out.peak_24h.max(window(h));
        if l == 0 || limited(h - 1) {
            continue;
        }
        out.hits += 1;
        out.last_hit_hour = Some(h);
        if h - 23 >= from_hour {
            at_hits.push(window(h));
        }
    }
    at_hits.sort_unstable();
    out.estimate = at_hits.get(at_hits.len() / 2).copied();
    out.low = at_hits.first().copied();
    out.high = at_hits.last().copied();
    out
}

/// Where an answer to the *arr came from, in the order the page lists them.
pub const ORIGINS: [&str; 5] = ["hit", "miss", "coalesced", "stale", "error"];

/// Answers predatarr gave the *arr: how many by origin, and how long they took.
#[derive(Debug, Clone, Default)]
pub struct AnswerAgg {
    /// Every answer, errors included: what the *arr waited.
    pub all: Hist,
    /// Answers from the cache, and those that waited for the indexer (`miss` and `coalesced`).
    pub cached: Hist,
    pub upstream: Hist,
    pub hits: i64,
    pub misses: i64,
    pub coalesced: i64,
    pub stale: i64,
    pub errors: i64,
    pub releases: i64,
    pub filtered: i64,
    pub extras: i64,
}

impl AnswerAgg {
    fn add(&mut self, r: &AnswerRow, origin: &str) {
        let n = r.answers.max(0);
        self.all.add(r.bucket, n, r.ms_sum, r.ms_max);
        match origin {
            "hit" => {
                self.hits += n;
                self.cached.add(r.bucket, n, r.ms_sum, r.ms_max);
            }
            "miss" | "coalesced" => {
                if origin == "miss" {
                    self.misses += n;
                } else {
                    self.coalesced += n;
                }
                self.upstream.add(r.bucket, n, r.ms_sum, r.ms_max);
            }
            "stale" => self.stale += n,
            _ => self.errors += n,
        }
        self.releases += r.releases.max(0);
        self.filtered += r.filtered.max(0);
        self.extras += r.extras.max(0);
    }
}

/// Everything `proxy_answer` knows over a range.
#[derive(Debug, Clone, Default)]
pub struct AnswerSummary {
    pub total: AnswerAgg,
    pub by_hour: BTreeMap<i64, AnswerAgg>,
    pub by_origin: BTreeMap<&'static str, Hist>,
    pub by_kind: BTreeMap<&'static str, AnswerAgg>,
    pub by_instance: BTreeMap<i64, AnswerAgg>,
    pub by_indexer: BTreeMap<i64, AnswerAgg>,
}

/// Group stored answer rows by hour, origin, kind, instance and indexer.
pub fn summarize_answers(rows: &[AnswerRow]) -> AnswerSummary {
    let mut out = AnswerSummary::default();
    for r in rows {
        let Some(origin) = ORIGINS.into_iter().find(|o| *o == r.origin) else { continue };
        let Some(kind) = QUERY_KINDS.into_iter().find(|k| *k == r.kind) else { continue };
        out.total.add(r, origin);
        out.by_hour.entry(r.hour).or_default().add(r, origin);
        out.by_origin.entry(origin).or_default().add(r.bucket, r.answers, r.ms_sum, r.ms_max);
        out.by_kind.entry(kind).or_default().add(r, origin);
        out.by_instance.entry(r.instance_id).or_default().add(r, origin);
        out.by_indexer.entry(r.indexer_id).or_default().add(r, origin);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, outcome: &str, ms: i64, calls: i64) -> CallRow {
        CallRow {
            indexer_id: 1,
            period: 100,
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
        assert_eq!(ix.by_period[&100].ok.calls, 6, "grabs are not searches");
        assert_eq!(ix.by_period[&100].failed, 1);
        assert_eq!(ix.by_period[&100].grabs, 3);
        assert!(!ix.by_kind.contains_key("bogus"));
    }

    fn at(hour: i64, kind: &str, outcome: &str, calls: i64) -> CallRow {
        CallRow { period: hour, ..row(kind, outcome, 100, calls) }
    }

    #[test]
    fn a_limit_is_estimated_from_the_calls_in_the_24_hours_before_each_hit() {
        // Three days of 10 searches an hour, 60 more in hour 50.
        let mut rows: Vec<CallRow> = (0..72).map(|h| at(h, "search", "ok", 10)).collect();
        rows.push(at(50, "search", "ok", 60));
        // A hit whose 24 hours reach before the data counts, but gives no estimate.
        rows.push(at(10, "search", LIMITED, 1));
        // Consecutive limited hours are one hit; refused calls are not counted as calls.
        rows.push(at(40, "rss", LIMITED, 3));
        rows.push(at(41, "search", LIMITED, 5));
        rows.push(at(60, "search", LIMITED, 2));
        // Grabs, never limited.
        rows.push(at(40, "grab", "ok", 2));
        rows.push(at(60, "grab", "ok", 2));
        rows.push(at(70, "grab", "indexer_error", 1));
        let l = limits(&rows, 0)[&1];
        let s = l.searches;
        assert_eq!(s.hits, 3, "{s:?}");
        assert_eq!(s.last_hit_hour, Some(60));
        // Hour 40: hours 17..=40, 240 calls. Hour 60: hours 37..=60 with hour 50's extra, 300.
        assert_eq!((s.low, s.high), (Some(240), Some(300)));
        assert_eq!(s.estimate, Some(300), "the upper median of two");
        assert_eq!(s.peak_24h, 300);
        let d = l.downloads;
        assert_eq!((d.hits, d.estimate, d.last_hit_hour), (0, None, None));
        assert_eq!(d.peak_24h, 4, "every grab that reached the indexer counts");
    }

    #[test]
    fn without_calls_there_is_no_estimate() {
        assert!(limits(&[], 0).is_empty());
        assert_eq!(estimate(&BTreeMap::new(), 0), LimitEstimate::default());
    }

    fn answer(origin: &str, hour: i64, instance_id: i64, ms: i64, answers: i64) -> AnswerRow {
        AnswerRow {
            hour,
            instance_id,
            indexer_id: 9,
            kind: "search".to_owned(),
            origin: origin.to_owned(),
            bucket: bucket_of(ms),
            answers,
            ms_sum: ms * answers,
            ms_max: ms,
            releases: 2 * answers,
            filtered: 1,
            extras: 0,
        }
    }

    #[test]
    fn answers_split_into_cache_and_indexer_times_by_hour_and_instance() {
        let mut rows = vec![
            answer("hit", 10, 1, 5, 8),
            answer("miss", 10, 1, 900, 1),
            answer("coalesced", 11, 2, 700, 1),
            answer("stale", 11, 2, 3000, 1),
            answer("error", 11, 1, 20, 2),
            answer("bogus", 11, 1, 1, 1),
        ];
        rows[1].extras = 3;
        rows.push(AnswerRow { kind: "grab".to_owned(), ..answer("hit", 11, 1, 1, 1) });
        let s = summarize_answers(&rows);
        let t = &s.total;
        assert_eq!((t.hits, t.misses, t.coalesced, t.stale, t.errors), (8, 1, 1, 1, 2));
        assert_eq!(t.all.calls, 13, "every answer the *arr waited for, errors too");
        assert_eq!((t.cached.calls, t.upstream.calls), (8, 2));
        assert_eq!(t.cached.summary().avg_ms, Some(5));
        assert_eq!(t.upstream.summary().avg_ms, Some(800));
        assert_eq!((t.releases, t.filtered, t.extras), (26, 5, 3));
        assert_eq!(s.by_hour[&10].all.calls, 9);
        assert_eq!(s.by_hour[&11].all.calls, 4);
        assert_eq!(s.by_instance[&2].coalesced, 1);
        assert_eq!(s.by_instance[&1].errors, 2);
        assert_eq!(s.by_origin["stale"].summary().max_ms, Some(3000));
        assert_eq!(s.by_kind["search"].all.calls, 13);
        assert!(!s.by_kind.contains_key("grab"));
    }
}
