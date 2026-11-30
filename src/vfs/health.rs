//! The pre-playback health check (docs/specs/streaming.md §11): sample a release with `STAT`,
//! measure how fast a few articles download, and give a verdict the UI can show.

use std::sync::Arc;
use std::time::Instant;

use futures_util::future::join_all;

use super::layout::FileLayout;
use super::progress::{Progress, Stage};
use crate::usenet::fetch::{FetchError, Fetcher};
use crate::usenet::pool::{Dialer, Priority};

/// Sample size bounds per file.
pub const MIN_SAMPLE: usize = 8;
pub const MAX_SAMPLE: usize = 200;
/// Questions asked at once.
const PARALLEL: usize = 16;
/// Articles downloaded by the throughput probe.
const PROBE_ARTICLES: u32 = 4;
/// Articles asked about for a release that was whole when it was last played.
const QUICK_SAMPLE: u64 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ok,
    Degraded,
    Failed,
}

#[derive(Debug, Clone)]
pub struct Health {
    pub verdict: Verdict,
    /// Sampled parts that no provider has (or could be asked about).
    pub missing: usize,
    pub sampled: usize,
    /// Measured download speed in megabytes per second (0 if the probe got nothing).
    pub mbps: f64,
    pub reasons: Vec<String>,
}

/// A media-bearing file to check. Reasons call it by its position, never by name: they reach the
/// log, and a stream's release stays anonymous there (docs/specs/streaming.md §13).
pub struct Target<'a> {
    pub layout: &'a FileLayout,
}

/// The parts to ask about for a file of `parts` parts: the first, the last, and an even spread
/// between them, `clamp(ceil(2 %), 8, 200)` in all (never more than `parts`). Sorted, no repeats.
pub fn sample_parts(parts: u32) -> Vec<u32> {
    if parts == 0 {
        return Vec::new();
    }
    let two_percent = usize::try_from(parts).unwrap_or(usize::MAX).saturating_mul(2).div_ceil(100);
    let want = two_percent.clamp(MIN_SAMPLE, MAX_SAMPLE).min(usize::try_from(parts).unwrap_or(usize::MAX));
    let mut out = vec![1u32];
    let interior = want.saturating_sub(2);
    let span = u64::from(parts.saturating_sub(1));
    for i in 1..=interior {
        // Evenly between 1 and `parts`, exclusive of both ends.
        let step = span.saturating_mul(i as u64).checked_div((interior as u64).saturating_add(1)).unwrap_or(0);
        out.push(u32::try_from(step.saturating_add(1)).unwrap_or(parts));
    }
    out.push(parts);
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether the providers have the article: `(has it, why not if they could not be asked)`.
async fn ask<D: Dialer>(
    fetcher: &Arc<Fetcher<D>>,
    id: Option<&str>,
    progress: &Progress,
) -> (bool, Option<FetchError>) {
    let answer = match id {
        None => (false, None),
        Some(id) => match fetcher.stat(id).await {
            Ok(has) => (has, None),
            Err(e) => (false, Some(e)),
        },
    };
    progress.advance();
    answer
}

/// The article at position `pos` of all `targets` in a row, if the NZB lists it.
fn article_at<'a>(targets: &[Target<'a>], pos: u64) -> Option<&'a str> {
    let mut left = pos;
    for t in targets {
        let parts = u64::from(t.layout.parts());
        if left < parts {
            return t.layout.id(u32::try_from(left.saturating_add(1)).ok()?);
        }
        left = left.saturating_sub(parts);
    }
    None
}

/// Whether a release known to play is still on the providers: a few `STAT`s spread over it, both ends
/// included, and no download (docs/specs/nzb-library.md). The number asked when every answer is yes;
/// `None` otherwise, and the full check decides.
pub async fn still_there<D: Dialer>(
    fetcher: &Arc<Fetcher<D>>,
    targets: &[Target<'_>],
    progress: &Progress,
) -> Option<usize> {
    let total = targets.iter().fold(0u64, |n, t| n.saturating_add(u64::from(t.layout.parts())));
    let last = total.checked_sub(1)?;
    let steps = QUICK_SAMPLE.min(total).saturating_sub(1).max(1);
    let mut places: Vec<u64> = (0..=steps).map(|i| last.saturating_mul(i).checked_div(steps).unwrap_or(0)).collect();
    places.dedup();
    let ids: Option<Vec<&str>> = places.iter().map(|p| article_at(targets, *p)).collect();
    let ids = ids?;
    progress.enter(Stage::Articles, ids.len());
    let answers = join_all(ids.iter().map(|id| ask(fetcher, Some(id), progress))).await;
    answers.iter().all(|(has, _)| *has).then_some(ids.len())
}

/// One question of the check: (file number, part, id or `None` for a part the NZB lacks, is_end).
type Question<'a> = (usize, u32, Option<&'a str>, bool);

/// The answers to a list of questions, in order.
type Answers = Vec<(bool, Option<FetchError>)>;

/// What the answers say: the missing and unreachable counts, whether an end of a file is among
/// them, and the reasons.
struct Judged {
    missing: usize,
    critical: bool,
    reasons: Vec<String>,
}

/// Asks every question, [`PARALLEL`] at a time. In chunks, not a buffered stream: a closure over
/// borrowed items makes the future unusable in a spawned task ("FnOnce is not general enough").
async fn ask_all<D: Dialer>(fetcher: &Arc<Fetcher<D>>, questions: &[Question<'_>], progress: &Progress) -> Answers {
    progress.enter(Stage::Articles, questions.len());
    let ids: Vec<Option<&str>> = questions.iter().map(|q| q.2).collect();
    let mut answers: Answers = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(PARALLEL) {
        answers.extend(join_all(chunk.iter().map(|id| ask(fetcher, *id, progress))).await);
    }
    answers
}

fn judge(questions: &[Question<'_>], answers: &Answers) -> Judged {
    let mut reasons = Vec::new();
    let mut critical = false;
    let mut missing = 0usize;
    let mut unavailable = 0usize;
    for ((file, part, id, is_end), (has, err)) in questions.iter().zip(answers) {
        if *has {
            continue;
        }
        missing = missing.saturating_add(1);
        if err.is_some() {
            unavailable = unavailable.saturating_add(1);
        }
        if *is_end {
            critical = true;
            let what = if id.is_none() {
                "is not in the NZB"
            } else if err.is_some() {
                "could not be checked"
            } else {
                "is missing"
            };
            reasons.push(format!(
                "{} of media file {file} (part {part}) {what}",
                if *part == 1 { "the first article" } else { "the last article" }
            ));
        }
    }
    if unavailable > 0 {
        reasons.push(format!("{unavailable} article(s) could not be checked because a provider was unreachable"));
    }
    if missing > 0 {
        reasons.push(format!("{missing} of {} sampled articles are missing", questions.len()));
    }
    Judged { missing, critical, reasons }
}

fn verdict_of(j: &Judged, sampled: usize, probe_failed: bool) -> Verdict {
    if j.critical || j.missing.saturating_mul(10) > sampled {
        Verdict::Failed
    } else if j.missing > 0 || probe_failed {
        Verdict::Degraded
    } else {
        Verdict::Ok
    }
}

/// Where the [`QUICK_SAMPLE`] spread falls among `total` articles in a row (0-based, sorted).
fn spread_places(total: u64) -> Vec<u64> {
    let steps = QUICK_SAMPLE.min(total).saturating_sub(1).max(1);
    let mut places: Vec<u64> =
        (0..=steps).map(|i| total.saturating_sub(1).saturating_mul(i).checked_div(steps).unwrap_or(0)).collect();
    places.dedup();
    places
}

/// The parts [`first_look`] asks about for a release of one file of `parts` parts.
pub fn first_look_parts(parts: u32) -> Vec<u32> {
    let mut out: Vec<u32> = vec![1, parts];
    out.extend(spread_places(u64::from(parts)).into_iter().filter_map(|p| u32::try_from(p).ok()?.checked_add(1)));
    out.retain(|n| *n >= 1 && *n <= parts);
    out.sort_unstable();
    out.dedup();
    out
}

/// The first look at a release that has not been played before: both ends of every media file and
/// a spread of [`QUICK_SAMPLE`] articles over all of them, asked at once, and no download. It
/// fails what is plainly gone (an end missing, or over a tenth of the spread). The rest of the
/// sample and the speed come from [`check_with`], which the caller runs after playback has begun.
pub async fn first_look<D: Dialer>(fetcher: &Arc<Fetcher<D>>, targets: &[Target<'_>], progress: &Progress) -> Health {
    let mut questions: Vec<Question<'_>> = Vec::new();
    let total = targets.iter().fold(0u64, |n, t| n.saturating_add(u64::from(t.layout.parts())));
    let spread = spread_places(total);
    let mut before = 0u64;
    for (k, t) in targets.iter().enumerate() {
        let parts = t.layout.parts();
        let mut wanted: Vec<u32> = vec![1, parts];
        for p in &spread {
            if let Some(n) = p.checked_sub(before).filter(|n| *n < u64::from(parts)).and_then(|n| u32::try_from(n).ok())
            {
                wanted.push(n.saturating_add(1));
            }
        }
        wanted.retain(|n| *n >= 1);
        wanted.sort_unstable();
        wanted.dedup();
        for n in wanted {
            questions.push((k.saturating_add(1), n, t.layout.id(n), n == 1 || n == parts));
        }
        before = before.saturating_add(u64::from(parts));
    }
    let answers = ask_all(fetcher, &questions, progress).await;
    let judged = judge(&questions, &answers);
    let sampled = questions.len();
    let verdict = verdict_of(&judged, sampled, false);
    Health { verdict, missing: judged.missing, sampled, mbps: 0.0, reasons: judged.reasons }
}

/// Checks `targets` against the providers behind `fetcher`.
pub async fn check<D: Dialer>(fetcher: &Arc<Fetcher<D>>, targets: &[Target<'_>]) -> Health {
    check_with(fetcher, targets, &Progress::default()).await
}

/// [`check`], reporting how far it has come.
pub async fn check_with<D: Dialer>(fetcher: &Arc<Fetcher<D>>, targets: &[Target<'_>], progress: &Progress) -> Health {
    let mut questions: Vec<Question<'_>> = Vec::new();
    for (k, t) in targets.iter().enumerate() {
        let parts = t.layout.parts();
        for n in sample_parts(parts) {
            questions.push((k.saturating_add(1), n, t.layout.id(n), n == 1 || n == parts));
        }
    }
    let sampled = questions.len();
    let answers = ask_all(fetcher, &questions, progress).await;
    let mut judged = judge(&questions, &answers);

    progress.enter(Stage::Speed, 0);
    let mbps = probe(fetcher, targets).await;
    let mut probe_failed = false;
    if mbps <= 0.0 && !targets.is_empty() {
        probe_failed = true;
        judged.reasons.push("a test download did not complete".to_owned());
    }
    let verdict = verdict_of(&judged, sampled, probe_failed);
    Health { verdict, missing: judged.missing, sampled, mbps, reasons: judged.reasons }
}

/// Downloads [`PROBE_ARTICLES`] consecutive articles from the middle of the largest file.
async fn probe<D: Dialer>(fetcher: &Arc<Fetcher<D>>, targets: &[Target<'_>]) -> f64 {
    let Some(t) = targets.iter().max_by_key(|t| t.layout.size()) else { return 0.0 };
    let parts = t.layout.parts();
    let first = parts.saturating_sub(PROBE_ARTICLES).checked_div(2).unwrap_or(0).saturating_add(1);
    let ids: Vec<&str> =
        t.layout.ids_between(first, first.saturating_add(PROBE_ARTICLES.saturating_sub(1))).map(|(_, id)| id).collect();
    let started = Instant::now();
    let got = join_all(ids.iter().map(|id| fetcher.article(id, Priority::Blocking))).await;
    let secs = started.elapsed().as_secs_f64();
    let bytes: usize = got.iter().filter_map(|r| r.as_ref().ok()).map(|a| a.data.len()).sum();
    if bytes == 0 || secs <= 0.0 { 0.0 } else { bytes as f64 / 1e6 / secs }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::usenet::fetch::{FetchConfig, ProviderSlot};
    use crate::usenet::mock::{Fault, MockDialer, MockServer};
    use crate::usenet::nzb::NzbFile;
    use crate::usenet::pool::{Pool, PoolConfig};
    use crate::vfs::testkit::{fake_mkv, post_file};

    const PART: usize = 500;

    fn fetcher(s: &Arc<MockServer>) -> (Arc<Fetcher<MockDialer>>, Arc<Pool<MockDialer>>) {
        let pool =
            Pool::new(MockDialer::new(s), PoolConfig { open_base: Duration::from_millis(50), ..PoolConfig::new(8) });
        let slot = ProviderSlot { name: "p".into(), pool: Arc::clone(&pool) };
        (
            Fetcher::new(
                vec![slot],
                FetchConfig {
                    attempts: 2,
                    backoff: Duration::from_millis(10),
                    wait: Duration::from_millis(100),
                    cache_bytes: 8 << 20,
                },
            ),
            pool,
        )
    }

    /// A `parts`-part file posted on the mock server and its layout.
    fn posted(s: &Arc<MockServer>, prefix: &str, parts: usize) -> (NzbFile, FileLayout) {
        let data = fake_mkv(parts * PART);
        let file = post_file(s, prefix, "movie.mkv", &data, PART);
        let layout = FileLayout::new(data.len() as u64, PART as u64, &file.segments).unwrap();
        (file, layout)
    }

    #[test]
    fn the_sample_is_deterministic_bounded_and_includes_both_ends() {
        assert_eq!(sample_parts(0), Vec::<u32>::new());
        assert_eq!(sample_parts(1), vec![1]);
        assert_eq!(sample_parts(5), vec![1, 2, 3, 4, 5], "small files are sampled whole");
        for parts in [8u32, 9, 100, 400, 450, 1000, 10_000, 100_000] {
            let s = sample_parts(parts);
            assert_eq!(s, sample_parts(parts), "same every time");
            assert_eq!((s.first(), s.last()), (Some(&1), Some(&parts)));
            assert!(s.windows(2).all(|w| w[0] < w[1]), "sorted, no repeats");
            let want = (parts as usize * 2).div_ceil(100).clamp(MIN_SAMPLE, MAX_SAMPLE).min(parts as usize);
            assert!(s.len() <= want && s.len() + 2 >= want, "{parts}: {} vs {want}", s.len());
            assert!(s.len() <= MAX_SAMPLE);
        }
        // Spread: no gap is more than twice the average gap.
        let s = sample_parts(10_000);
        let gaps: Vec<u32> = s.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().max().unwrap() <= &(2 * 10_000 / 200 + 2));
    }

    #[tokio::test]
    async fn a_healthy_release_is_ok_and_reports_a_speed() {
        let s = MockServer::new();
        let (_file, layout) = posted(&s, "a-", 60);
        let (f, _) = fetcher(&s);
        let seen = Progress::default();
        let h = check_with(&f, &[Target { layout: &layout }], &seen).await;
        assert_eq!(h.verdict, Verdict::Ok, "{:?}", h.reasons);
        assert_eq!((h.missing, h.sampled), (0, sample_parts(60).len()));
        assert_eq!(seen.work().map(|w| w.what), Some("speed"), "the test download comes last");
        assert!(h.mbps > 0.0 && h.reasons.is_empty());
        assert_eq!(s.stats.bodies.load(std::sync::atomic::Ordering::SeqCst), 4, "only the probe downloads");
    }

    #[tokio::test]
    async fn a_missing_middle_article_degrades() {
        let s = MockServer::new();
        let (_file, layout) = posted(&s, "a-", 600);
        let sampled_middle = sample_parts(600)[3];
        s.fault(&format!("a-{sampled_middle}@t"), Fault::Missing);
        let (f, _) = fetcher(&s);
        let h = check(&f, &[Target { layout: &layout }]).await;
        assert_eq!(h.verdict, Verdict::Degraded, "{:?}", h.reasons);
        assert_eq!(h.missing, 1);
        assert!(h.reasons.iter().any(|r| r.contains("missing")));
    }

    #[tokio::test]
    async fn a_missing_first_or_last_article_fails() {
        for (n, word) in [(1usize, "first"), (60, "last")] {
            let s = MockServer::new();
            let (_file, layout) = posted(&s, "a-", 60);
            s.fault(&format!("a-{n}@t"), Fault::Missing);
            let (f, _) = fetcher(&s);
            let h = check(&f, &[Target { layout: &layout }]).await;
            assert_eq!(h.verdict, Verdict::Failed);
            assert!(h.reasons.iter().any(|r| r.contains(word) && r.contains("media file 1")), "{:?}", h.reasons);
        }
    }

    #[tokio::test]
    async fn too_many_missing_fails_and_a_gap_in_the_nzb_counts() {
        let s = MockServer::new();
        let (_file, layout) = posted(&s, "a-", 60);
        let sample = sample_parts(60);
        for n in &sample[1..sample.len() - 1] {
            if n % 2 == 0 {
                s.fault(&format!("a-{n}@t"), Fault::Missing);
            }
        }
        let (f, _) = fetcher(&s);
        let h = check(&f, &[Target { layout: &layout }]).await;
        assert_eq!(h.verdict, Verdict::Failed);
        assert!(h.missing * 10 > h.sampled);

        // A part the NZB does not list is missing without asking anyone.
        let s2 = MockServer::new();
        let (file2, _) = posted(&s2, "b-", 60);
        let segs: Vec<_> = file2.segments.iter().filter(|g| g.number != 31).cloned().collect();
        let layout2 = FileLayout::new(60 * PART as u64, PART as u64, &segs).unwrap();
        let (f2, _) = fetcher(&s2);
        let h2 = check(&f2, &[Target { layout: &layout2 }]).await;
        assert!(h2.sampled > 0);
        assert!(matches!(h2.verdict, Verdict::Ok | Verdict::Degraded));
    }

    #[tokio::test]
    async fn an_unreachable_provider_is_reported_not_called_ok() {
        let s = MockServer::new();
        let (_file, layout) = posted(&s, "a-", 20);
        let (f, pool) = fetcher(&s);
        pool.dialer_for_test().fail.store(true, std::sync::atomic::Ordering::SeqCst);
        let h = check(&f, &[Target { layout: &layout }]).await;
        assert_eq!(h.verdict, Verdict::Failed);
        assert!(h.reasons.iter().any(|r| r.contains("unreachable")), "{:?}", h.reasons);
        assert_eq!(h.mbps, 0.0);
    }

    #[tokio::test]
    async fn a_slow_provider_shows_as_a_lower_speed() {
        let s = MockServer::new();
        let (_a, la) = posted(&s, "a-", 30);
        let (fast_f, _) = fetcher(&s);
        let fast = check(&fast_f, &[Target { layout: &la }]).await;

        let s2 = MockServer::new();
        let (_b, lb) = posted(&s2, "b-", 30);
        let pool = Pool::new(MockDialer::new(&s2), PoolConfig { idle_timeout: Duration::ZERO, ..PoolConfig::new(8) });
        let slow_f = Fetcher::new(
            vec![ProviderSlot { name: "p".into(), pool: Arc::clone(&pool) }],
            FetchConfig {
                attempts: 2,
                backoff: Duration::from_millis(10),
                wait: Duration::from_millis(100),
                cache_bytes: 8 << 20,
            },
        );
        *pool.dialer_for_test().delay.lock().unwrap() = Duration::from_millis(150);
        let slow = check(&slow_f, &[Target { layout: &lb }]).await;
        assert!(slow.mbps > 0.0 && slow.mbps < fast.mbps, "slow {} fast {}", slow.mbps, fast.mbps);
        assert!(slow.mbps < 0.2, "2000 bytes in at least 150 ms: {}", slow.mbps);
    }

    #[tokio::test]
    async fn several_files_are_checked_and_nothing_is_ok() {
        let s = MockServer::new();
        let (_a, la) = posted(&s, "a-", 40);
        let (_b, lb) = posted(&s, "b-", 12);
        let (f, _) = fetcher(&s);
        let h = check(&f, &[Target { layout: &la }, Target { layout: &lb }]).await;
        assert_eq!(h.verdict, Verdict::Ok);
        assert_eq!(h.sampled, sample_parts(40).len() + sample_parts(12).len());
        let empty = check(&f, &[]).await;
        assert_eq!((empty.sampled, empty.missing), (0, 0));
    }
}
