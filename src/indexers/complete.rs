//! Whether a Usenet release is complete before the *arr gets it (indexer-proxy spec §5.8): a few
//! articles of every data file are asked about with `STAT` through the stream's providers, and a
//! release that is clearly incomplete is refused like a release that is gone.
//!
//! Nothing here takes a name: the outcome is counts only, so it can reach the log as it is.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::join_all;

use crate::usenet::fetch::Fetcher;
use crate::usenet::nzb::{Nzb, NzbFile};
use crate::usenet::pool::Dialer;

/// Articles asked about in all, at most.
pub const MAX_ASKED: usize = 120;
/// Articles asked about per file, at most.
const PER_FILE: usize = 8;
/// Questions asked at once.
const PARALLEL: usize = 16;
/// The *arr waits on the HTTP answer: the whole check gets this long, then the release goes through.
pub const BUDGET: Duration = Duration::from_secs(8);
/// How long a verdict is remembered: a refused release that comes back is refused without a check
/// or a grab.
pub const REMEMBER_SECS: i64 = 6 * 3600;
/// Verdicts kept at most; the oldest half is dropped beyond it.
const REMEMBER_MAX: usize = 20_000;
/// Fewest missing articles that can refuse a release, so one unlucky answer never does.
const MIN_MISSING: usize = 3;
/// The missing share that refuses a release when it has little or no recovery data.
const MIN_SHARE: f64 = 0.10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Every sampled article (or nearly) is there.
    Complete,
    /// More is missing than the release's recovery data could repair, by a wide margin.
    Incomplete,
    /// Too few answers to tell (providers unreachable, the time ran out, nothing to ask).
    Unknown,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Complete => "complete",
            Verdict::Incomplete => "incomplete",
            Verdict::Unknown => "unknown",
        }
    }
}

/// What to ask: one entry per sampled article, `None` for an article the NZB itself lacks.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub questions: Vec<Option<String>>,
    /// Recovery (PAR2 volume) bytes per data byte, as posted.
    pub recovery: f64,
}

/// How the check went: counts only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    pub verdict: Verdict,
    pub asked: usize,
    pub missing: usize,
    /// Questions without an answer (a provider error or the time ran out).
    pub unanswered: usize,
    pub recovery: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Data,
    Recovery,
    /// Small extras that never decide a download: `.par2` index, `.nfo`, `.sfv`, images, …
    Other,
}

fn role(f: &NzbFile) -> Role {
    let Some(name) = f.name_from_subject() else { return Role::Data };
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".par2") {
        return if lower.contains(".vol") { Role::Recovery } else { Role::Other };
    }
    const EXTRAS: [&str; 9] = [".nfo", ".sfv", ".nzb", ".txt", ".jpg", ".jpeg", ".png", ".srr", ".srs"];
    if EXTRAS.iter().any(|e| lower.ends_with(e)) { Role::Other } else { Role::Data }
}

/// The part count a yEnc subject announces (`… (1/90)`), when it has one.
fn announced_parts(subject: &str) -> Option<u32> {
    let open = subject.rfind('(')?;
    let inner = subject.get(open.checked_add(1)?..)?;
    let close = inner.find(')')?;
    let (_, total) = inner.get(..close)?.split_once('/')?;
    let n: u32 = total.trim().parse().ok()?;
    (1..=1_000_000).contains(&n).then_some(n)
}

/// `k` positions in `1..=parts`: both ends and an even spread between them; one is the middle.
fn spread(parts: u32, k: usize) -> Vec<u32> {
    if parts == 0 || k == 0 {
        return Vec::new();
    }
    if k == 1 {
        return vec![parts.div_ceil(2)];
    }
    let span = u64::from(parts.saturating_sub(1));
    let steps = (k as u64).saturating_sub(1);
    let mut out: Vec<u32> = (0..=steps)
        .map(|i| {
            let at = span.saturating_mul(i).checked_div(steps).unwrap_or(0).saturating_add(1);
            u32::try_from(at).unwrap_or(parts)
        })
        .collect();
    out.dedup();
    out
}

/// The articles to ask about for `nzb`: up to [`PER_FILE`] per data file, [`MAX_ASKED`] in all
/// (with many files, an even spread of them, one article each).
pub fn plan(nzb: &Nzb) -> Plan {
    let mut data: Vec<&NzbFile> = Vec::new();
    let (mut data_bytes, mut recovery_bytes) = (0u64, 0u64);
    for f in &nzb.files {
        match role(f) {
            Role::Data => {
                data_bytes = data_bytes.saturating_add(f.encoded_bytes());
                data.push(f);
            }
            Role::Recovery => recovery_bytes = recovery_bytes.saturating_add(f.encoded_bytes()),
            Role::Other => {}
        }
    }
    let recovery = if data_bytes == 0 { 0.0 } else { recovery_bytes as f64 / data_bytes as f64 };
    let chosen: Vec<&NzbFile> = if data.len() > MAX_ASKED {
        spread(u32::try_from(data.len()).unwrap_or(u32::MAX), MAX_ASKED)
            .into_iter()
            .filter_map(|i| data.get(usize::try_from(i).ok()?.checked_sub(1)?).copied())
            .collect()
    } else {
        data
    };
    let per_file = MAX_ASKED.checked_div(chosen.len()).unwrap_or(0).clamp(1, PER_FILE);
    let mut questions = Vec::new();
    for f in chosen {
        let last = f.segments.last().map_or(0, |s| s.number);
        let parts = last.max(announced_parts(&f.subject).unwrap_or(0));
        for n in spread(parts, per_file) {
            let id = f.segments.binary_search_by_key(&n, |s| s.number).ok().and_then(|i| f.segments.get(i));
            questions.push(id.map(|s| s.id.clone()));
        }
    }
    Plan { questions, recovery }
}

/// The verdict for `missing` of `answered` sampled articles, `asked` in all.
pub fn judge(asked: usize, answered: usize, missing: usize, recovery: f64) -> Verdict {
    if asked == 0 || answered.saturating_mul(2) < asked {
        return Verdict::Unknown;
    }
    let share = missing as f64 / answered as f64;
    if missing >= MIN_MISSING && share >= MIN_SHARE.max(2.0 * recovery) {
        Verdict::Incomplete
    } else {
        Verdict::Complete
    }
}

/// Ask the providers behind `fetcher` about `plan` within `budget`; what is not answered by then
/// counts as unanswered.
pub async fn check<D: Dialer>(fetcher: &Arc<Fetcher<D>>, plan: &Plan, budget: Duration) -> Outcome {
    let deadline = tokio::time::Instant::now() + budget;
    let asked = plan.questions.len();
    // Not in the NZB: missing without asking anyone.
    let mut missing = plan.questions.iter().filter(|q| q.is_none()).count();
    let ids: Vec<&str> = plan.questions.iter().filter_map(|q| q.as_deref()).collect();
    let mut answered_ids = 0usize;
    for chunk in ids.chunks(PARALLEL) {
        let Ok(answers) = tokio::time::timeout_at(deadline, join_all(chunk.iter().map(|id| fetcher.stat(id)))).await
        else {
            break;
        };
        for a in answers {
            match a {
                Ok(true) => answered_ids = answered_ids.saturating_add(1),
                Ok(false) => {
                    answered_ids = answered_ids.saturating_add(1);
                    missing = missing.saturating_add(1);
                }
                Err(_) => {}
            }
        }
    }
    let answered = answered_ids.saturating_add(asked.saturating_sub(ids.len()));
    Outcome {
        verdict: judge(asked, answered, missing, plan.recovery),
        asked,
        missing,
        unanswered: asked.saturating_sub(answered),
        recovery: plan.recovery,
    }
}

/// Verdicts by release file (the file cache's key), remembered [`REMEMBER_SECS`].
#[derive(Default)]
pub struct Verdicts {
    map: Mutex<HashMap<[u8; 32], (i64, Verdict)>>,
}

impl Verdicts {
    pub fn get(&self, key: &[u8; 32], now: i64) -> Option<Verdict> {
        let map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        map.get(key).filter(|(until, _)| *until > now).map(|(_, v)| *v)
    }

    /// Remember a decided verdict (an unknown one is asked again next time).
    pub fn put(&self, key: [u8; 32], verdict: Verdict, now: i64) {
        if verdict == Verdict::Unknown {
            return;
        }
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= REMEMBER_MAX {
            map.retain(|_, (until, _)| *until > now);
            if map.len() >= REMEMBER_MAX {
                let mut ends: Vec<i64> = map.values().map(|(u, _)| *u).collect();
                let mid = ends.len() / 2;
                let (_, cut, _) = ends.select_nth_unstable(mid);
                let cut = *cut;
                map.retain(|_, (until, _)| *until > cut);
            }
        }
        map.insert(key, (now.saturating_add(REMEMBER_SECS), verdict));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::usenet::fetch::{FetchConfig, ProviderSlot};
    use crate::usenet::mock::{Fault, MockDialer, MockServer};
    use crate::usenet::nzb::Segment;
    use crate::usenet::pool::{Pool, PoolConfig};

    fn file(name: &str, parts: u32, prefix: &str) -> NzbFile {
        NzbFile {
            subject: format!("[1/1] - \"{name}\" yEnc (1/{parts})"),
            poster: "p".into(),
            groups: vec!["alt.binaries.test".into()],
            segments: (1..=parts).map(|n| Segment { number: n, bytes: 1000, id: format!("{prefix}{n}@t") }).collect(),
        }
    }

    fn fetcher(s: &Arc<MockServer>) -> (Arc<Fetcher<MockDialer>>, Arc<Pool<MockDialer>>) {
        let pool =
            Pool::new(MockDialer::new(s), PoolConfig { open_base: Duration::from_millis(50), ..PoolConfig::new(8) });
        let slot = ProviderSlot { name: "p".into(), pool: Arc::clone(&pool) };
        let cfg = FetchConfig {
            attempts: 1,
            backoff: Duration::from_millis(5),
            wait: Duration::from_millis(50),
            cache_bytes: 1 << 20,
        };
        (Fetcher::new(vec![slot], cfg), pool)
    }

    fn post(s: &Arc<MockServer>, f: &NzbFile) {
        for seg in &f.segments {
            s.add_article(&seg.id, vec![b'x'; 10]);
        }
    }

    #[test]
    fn the_plan_samples_data_files_and_weighs_recovery() {
        let nzb = Nzb::new(vec![
            file("a.part01.rar", 100, "a"),
            file("a.part02.rar", 100, "b"),
            file("a.par2", 1, "c"),
            file("a.vol00+10.par2", 20, "d"),
            file("a.nfo", 1, "e"),
        ]);
        let p = plan(&nzb);
        assert_eq!(p.questions.len(), 2 * PER_FILE, "two data files, the most per file");
        assert!(p.questions.iter().all(|q| q.as_deref().is_some_and(|id| id.starts_with('a') || id.starts_with('b'))));
        assert!(p.questions.contains(&Some("a1@t".into())) && p.questions.contains(&Some("a100@t".into())));
        assert!((p.recovery - 0.1).abs() < 1e-9, "{}", p.recovery);

        // Many files: an even spread of them, one article each, never more than the cap.
        let many: Vec<NzbFile> = (0..500).map(|i| file(&format!("x.r{i:03}"), 50, &format!("f{i}-"))).collect();
        let p = plan(&Nzb::new(many));
        assert_eq!(p.questions.len(), MAX_ASKED);
        assert!(p.questions.contains(&Some("f0-25@t".into())) && p.questions.contains(&Some("f499-25@t".into())));
    }

    #[test]
    fn articles_the_nzb_lacks_are_planned_as_missing() {
        let mut f = file("movie.mkv", 40, "m");
        f.segments.retain(|s| s.number != 40 && s.number != 1);
        let p = plan(&Nzb::new(vec![f]));
        assert_eq!(p.questions.iter().filter(|q| q.is_none()).count(), 2, "the first and the announced last");
        assert_eq!(announced_parts("x \"a\" yEnc (1/90)"), Some(90));
        assert_eq!(announced_parts("no count"), None);
        assert_eq!(announced_parts("(1/0)"), None);
    }

    #[test]
    fn the_verdict_needs_a_clear_margin() {
        assert_eq!(judge(16, 16, 0, 0.1), Verdict::Complete);
        assert_eq!(judge(16, 16, 2, 0.0), Verdict::Complete, "two missing are never enough");
        assert_eq!(judge(100, 100, 15, 0.1), Verdict::Complete, "par2 might repair 15 % with 10 %");
        assert_eq!(judge(100, 100, 20, 0.1), Verdict::Incomplete);
        assert_eq!(judge(100, 100, 10, 0.0), Verdict::Incomplete, "no recovery: 10 % is fatal");
        assert_eq!(judge(100, 40, 40, 0.0), Verdict::Unknown, "fewer than half answered");
        assert_eq!(judge(0, 0, 0, 0.0), Verdict::Unknown);
    }

    #[tokio::test]
    async fn a_whole_release_passes_and_a_taken_down_one_does_not() {
        let s = MockServer::new();
        let good = file("good.mkv", 60, "g");
        post(&s, &good);
        let (f, _) = fetcher(&s);
        let p = plan(&Nzb::new(vec![good]));
        let o = check(&f, &p, BUDGET).await;
        assert_eq!((o.verdict, o.missing, o.unanswered), (Verdict::Complete, 0, 0));

        let gone = file("gone.mkv", 60, "z");
        post(&s, &gone);
        for n in 1..=60 {
            if n % 3 != 0 {
                s.fault(&format!("z{n}@t"), Fault::Missing);
            }
        }
        let o = check(&f, &plan(&Nzb::new(vec![gone])), BUDGET).await;
        assert_eq!(o.verdict, Verdict::Incomplete, "{o:?}");
        assert!(o.missing >= 3);
    }

    #[tokio::test]
    async fn an_unreachable_provider_is_unknown_not_incomplete() {
        let s = MockServer::new();
        let rel = file("r.mkv", 30, "r");
        post(&s, &rel);
        let (f, pool) = fetcher(&s);
        pool.dialer_for_test().fail.store(true, std::sync::atomic::Ordering::SeqCst);
        let o = check(&f, &plan(&Nzb::new(vec![rel])), Duration::from_secs(2)).await;
        assert_eq!(o.verdict, Verdict::Unknown, "{o:?}");
    }

    #[tokio::test]
    async fn the_time_budget_bounds_the_check() {
        let s = MockServer::new();
        let rel = file("slow.mkv", 200, "s");
        post(&s, &rel);
        let (f, pool) = fetcher(&s);
        *pool.dialer_for_test().delay.lock().unwrap() = Duration::from_millis(400);
        let started = std::time::Instant::now();
        let o = check(&f, &plan(&Nzb::new(vec![rel])), Duration::from_millis(150)).await;
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
        assert_eq!(o.verdict, Verdict::Unknown);
    }

    #[test]
    fn verdicts_are_remembered_for_a_while_and_bounded() {
        let v = Verdicts::default();
        v.put([1; 32], Verdict::Incomplete, 100);
        v.put([2; 32], Verdict::Unknown, 100);
        assert_eq!(v.get(&[1; 32], 200), Some(Verdict::Incomplete));
        assert_eq!(v.get(&[2; 32], 200), None, "unknown is asked again");
        assert_eq!(v.get(&[1; 32], 100 + REMEMBER_SECS), None, "expired");
        for i in 0..(REMEMBER_MAX + 10) {
            let mut k = [0u8; 32];
            k[..8].copy_from_slice(&(i as u64).to_be_bytes());
            v.put(k, Verdict::Complete, i as i64);
        }
        assert!(v.map.lock().unwrap().len() <= REMEMBER_MAX);
    }
}
