//! Fetching decoded articles (docs/specs/streaming.md §6.2): cache, coalescing of identical
//! requests, provider failover and retries.
//!
//! The ladder for one article: for each provider (primaries before backups) up to `attempts`
//! tries on fresh connections with jittered backoff for connection errors; a `430` or an article
//! that fails its checksum goes straight to the next provider. If no provider has it, the result
//! is `Missing` (nobody has it) or `Unavailable` (some provider could not be asked).
//!
//! A provider that is paused (its breaker is open, or it answered "try later" to a connection)
//! tells the pool how long to wait. A read somebody is waiting for (`Blocking`) waits that out, up
//! to `wait` in all, and then asks again; a prefetch gives up at once, because the read that needs
//! the article will ask itself. Waiting costs no try, so a short limit never turns into
//! `Unavailable`; a provider that stays down for longer than `wait` still does.
//!
//! Each distinct article is fetched by one detached task, so it completes into the cache even if
//! every waiter went away, and a connection is never left held by a suspended future. A prefetch
//! that is no longer wanted is stopped explicitly with [`Fetcher::cancel`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::watch;
use tokio::task::AbortHandle;

use super::cache::ByteLru;
use super::client::{ArticleError, ClientError};
use serde::Serialize;

use super::pool::{Dialer, Pool, PoolError, PoolSnapshot, Priority};
use super::yenc;

/// A decoded article.
#[derive(Debug)]
pub struct Article {
    /// The file name from the yEnc header (often obfuscated).
    pub name: String,
    /// 1-based part number.
    pub part: u32,
    pub total: Option<u32>,
    pub file_size: u64,
    /// Zero-based offset of `data` in the file.
    pub begin: u64,
    pub data: Bytes,
    pub crc_verified: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    /// Every provider answered, and none has a good copy.
    #[error("article is missing on every provider")]
    Missing,
    /// At least one provider could not be asked (down, refused, unreachable) and none had it.
    #[error("providers unavailable")]
    Unavailable,
}

/// One provider's live state, with its name.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProviderSnapshot {
    pub name: String,
    #[serde(flatten)]
    pub pool: PoolSnapshot,
}

/// The fetcher's state for the diagnostics endpoint.
#[derive(Debug, Clone, Serialize)]
pub struct FetchSnapshot {
    /// In the order they are asked: primaries first.
    pub providers: Vec<ProviderSnapshot>,
    pub cache_hits: u64,
    pub fetched: u64,
    pub joined: u64,
    pub missing: u64,
    pub unavailable: u64,
    pub retries: u64,
    /// Times a read waited for a paused provider instead of failing.
    pub waits: u64,
    pub cache_entries: usize,
    pub cache_bytes: usize,
    pub cache_capacity_bytes: usize,
    /// Articles being fetched right now.
    pub in_flight: usize,
}

pub struct ProviderSlot<D: Dialer> {
    pub name: String,
    pub pool: Arc<Pool<D>>,
}

#[derive(Debug, Clone, Copy)]
pub struct FetchConfig {
    /// Tries per provider for connection errors.
    pub attempts: usize,
    /// Backoff before the second try; doubles each time. Jitter of up to half is added.
    pub backoff: Duration,
    /// Longest a `Blocking` read waits in all for a paused provider (a connection limit, an open
    /// breaker) before the article is reported unavailable. Zero: never wait.
    pub wait: Duration,
    /// Decoded bytes kept in the cache.
    pub cache_bytes: usize,
}

impl Default for FetchConfig {
    fn default() -> Self {
        FetchConfig {
            attempts: 4,
            backoff: Duration::from_millis(250),
            wait: Duration::from_secs(20),
            cache_bytes: 256 << 20,
        }
    }
}

#[derive(Default)]
pub struct FetchStats {
    pub cache_hits: AtomicU64,
    pub fetched: AtomicU64,
    pub joined: AtomicU64,
    pub missing: AtomicU64,
    pub unavailable: AtomicU64,
    pub retries: AtomicU64,
    pub waits: AtomicU64,
}

type Answer = Option<Result<Arc<Article>, FetchError>>;

struct Inflight {
    rx: watch::Receiver<Answer>,
    prio: Priority,
    generation: u64,
    abort: AbortHandle,
}

pub struct Fetcher<D: Dialer> {
    providers: Vec<ProviderSlot<D>>,
    cache: ByteLru<Article>,
    inflight: Mutex<HashMap<String, Inflight>>,
    next_generation: AtomicU64,
    cfg: FetchConfig,
    pub stats: FetchStats,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Removes the in-flight entry of a task when the task ends, however it ends.
struct Remove<D: Dialer> {
    fetcher: Arc<Fetcher<D>>,
    id: String,
    generation: u64,
}

impl<D: Dialer> Drop for Remove<D> {
    fn drop(&mut self) {
        let mut map = lock(&self.fetcher.inflight);
        if map.get(&self.id).is_some_and(|e| e.generation == self.generation) {
            map.remove(&self.id);
        }
    }
}

enum Outcome {
    Got(Arc<Article>),
    /// A clean `430`, or a copy that failed to decode.
    NotThere,
    /// The provider could not be asked.
    Down,
}

impl<D: Dialer> Fetcher<D> {
    /// `providers` in the order to try them: primaries first, then backups.
    pub fn new(providers: Vec<ProviderSlot<D>>, cfg: FetchConfig) -> Arc<Self> {
        Arc::new(Fetcher {
            providers,
            cache: ByteLru::new(cfg.cache_bytes),
            inflight: Mutex::new(HashMap::new()),
            next_generation: AtomicU64::new(1),
            cfg,
            stats: FetchStats::default(),
        })
    }

    /// The providers' pools and the fetcher's own counters.
    pub fn snapshot(&self) -> FetchSnapshot {
        let n = |c: &AtomicU64| c.load(Ordering::Relaxed);
        FetchSnapshot {
            providers: self
                .providers
                .iter()
                .map(|p| ProviderSnapshot { name: p.name.clone(), pool: p.pool.snapshot() })
                .collect(),
            cache_hits: n(&self.stats.cache_hits),
            fetched: n(&self.stats.fetched),
            joined: n(&self.stats.joined),
            missing: n(&self.stats.missing),
            unavailable: n(&self.stats.unavailable),
            retries: n(&self.stats.retries),
            waits: n(&self.stats.waits),
            cache_entries: self.cache.len(),
            cache_bytes: self.cache.bytes(),
            cache_capacity_bytes: self.cache.capacity(),
            in_flight: lock(&self.inflight).len(),
        }
    }

    /// The cached article, if there is one, without fetching.
    pub fn cached(&self, id: &str) -> Option<Arc<Article>> {
        self.cache.get(id)
    }

    /// Starts fetching `id` in the background at readahead priority unless it is cached or already
    /// on its way. Does not wait.
    pub fn prefetch(self: &Arc<Self>, id: &str) {
        if !self.cache.contains(id) {
            drop(self.join_or_start(id, Priority::Readahead));
        }
    }

    /// Whether some provider has `id` (`STAT`), asking primaries before backups. `Ok(false)` only when
    /// every provider answered that it has not; a provider that could not be asked and no other
    /// having it is `Unavailable`. A cached article counts as present.
    pub async fn stat(&self, id: &str) -> Result<bool, FetchError> {
        if self.cache.contains(id) {
            return Ok(true);
        }
        let mut unavailable = false;
        for slot in &self.providers {
            let mut answered = false;
            // A health check does not wait for a paused provider: it samples, and says "unknown".
            let mut pace = Pace::new(Duration::ZERO);
            loop {
                let mut lease = match slot.pool.acquire(Priority::Blocking).await {
                    Ok(l) => l,
                    Err(PoolError::Open { .. } | PoolError::Dial(ClientError::Auth)) => break,
                    Err(PoolError::Dial(_)) => {
                        if self.pause(&mut pace, Setback::Failed).await {
                            continue;
                        }
                        break;
                    }
                };
                match lease.stat(id).await {
                    Ok(true) => return Ok(true),
                    Ok(false) => {
                        answered = true;
                        break;
                    }
                    Err(_) => {
                        if !self.pause(&mut pace, Setback::Failed).await {
                            break;
                        }
                    }
                }
            }
            unavailable |= !answered;
        }
        if unavailable { Err(FetchError::Unavailable) } else { Ok(false) }
    }

    /// Fetches (or finds in the cache) one article.
    pub async fn article(self: &Arc<Self>, id: &str, prio: Priority) -> Result<Arc<Article>, FetchError> {
        if let Some(a) = self.cache.get(id) {
            self.stats.cache_hits.fetch_add(1, Ordering::Relaxed);
            return Ok(a);
        }
        let mut rx = self.join_or_start(id, prio);
        loop {
            if let Some(answer) = rx.borrow().clone() {
                return answer;
            }
            if rx.changed().await.is_err() {
                // The task was stopped (cancelled prefetch) or died.
                return match rx.borrow().clone() {
                    Some(answer) => answer,
                    None => Err(FetchError::Unavailable),
                };
            }
        }
    }

    /// Stops the background fetch of `id` if nobody is blocked on it (a prefetch the player no
    /// longer needs after a seek).
    pub fn cancel(&self, id: &str) {
        let mut map = lock(&self.inflight);
        if map.get(id).is_some_and(|e| e.prio == Priority::Readahead)
            && let Some(e) = map.remove(id)
        {
            e.abort.abort();
        }
    }

    fn join_or_start(self: &Arc<Self>, id: &str, prio: Priority) -> watch::Receiver<Answer> {
        let mut map = lock(&self.inflight);
        if let Some(e) = map.get(id)
            && (prio == Priority::Readahead || e.prio == Priority::Blocking)
        {
            self.stats.joined.fetch_add(1, Ordering::Relaxed);
            return e.rx.clone();
        }
        // New fetch; also when a blocking read finds only a low-priority one in flight, which
        // would leave it waiting behind prefetching. The old task keeps running into the cache.
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = watch::channel(None);
        let me = Arc::clone(self);
        let task_id = id.to_owned();
        let handle = tokio::spawn(async move {
            let _remove = Remove { fetcher: Arc::clone(&me), id: task_id.clone(), generation };
            let result = me.fetch_uncached(&task_id, prio).await;
            match &result {
                Ok(a) => {
                    me.stats.fetched.fetch_add(1, Ordering::Relaxed);
                    me.cache.insert(&task_id, Arc::clone(a), a.data.len());
                }
                Err(FetchError::Missing) => {
                    me.stats.missing.fetch_add(1, Ordering::Relaxed);
                }
                Err(FetchError::Unavailable) => {
                    me.stats.unavailable.fetch_add(1, Ordering::Relaxed);
                }
            }
            let _ = tx.send(Some(result));
        });
        map.insert(id.to_owned(), Inflight { rx: rx.clone(), prio, generation, abort: handle.abort_handle() });
        rx
    }

    async fn fetch_uncached(&self, id: &str, prio: Priority) -> Result<Arc<Article>, FetchError> {
        let mut unavailable = false;
        for slot in &self.providers {
            match self.try_provider(slot, id, prio).await {
                Outcome::Got(a) => return Ok(a),
                Outcome::NotThere => {}
                Outcome::Down => unavailable = true,
            }
        }
        Err(if unavailable { FetchError::Unavailable } else { FetchError::Missing })
    }

    async fn try_provider(&self, slot: &ProviderSlot<D>, id: &str, prio: Priority) -> Outcome {
        let budget = if prio == Priority::Blocking { self.cfg.wait } else { Duration::ZERO };
        let mut pace = Pace::new(budget);
        loop {
            let mut lease = match slot.pool.acquire(prio).await {
                Ok(l) => l,
                // A refused login does not mend by waiting.
                Err(PoolError::Dial(ClientError::Auth)) => return Outcome::Down,
                // Paused: wait for the end of the pause if that fits the budget, else give up.
                Err(PoolError::Open { retry_in }) => {
                    if self.pause(&mut pace, Setback::Paused(retry_in)).await {
                        continue;
                    }
                    return Outcome::Down;
                }
                Err(PoolError::Dial(ClientError::Busy(_))) => {
                    if self.pause(&mut pace, Setback::Limited).await {
                        continue;
                    }
                    return Outcome::Down;
                }
                Err(PoolError::Dial(_)) => {
                    if self.pause(&mut pace, Setback::Failed).await {
                        continue;
                    }
                    return Outcome::Down;
                }
            };
            let answer = lease.bodies(&[id], 1).await.pop();
            drop(lease);
            match answer {
                Some(Ok(raw)) => {
                    return match yenc::decode(&raw) {
                        Ok(part) => Outcome::Got(Arc::new(Article {
                            name: part.name,
                            part: part.part,
                            total: part.total,
                            file_size: part.file_size,
                            begin: part.begin,
                            data: Bytes::from(part.data),
                            crc_verified: part.crc_verified,
                        })),
                        // A damaged copy: another provider may hold a good one.
                        Err(_) => Outcome::NotThere,
                    };
                }
                Some(Err(ArticleError::NotFound)) => return Outcome::NotThere,
                // The provider said "try later": its pool now holds new connections back, so the
                // next acquire says how long to wait, and the budget bounds the waiting.
                Some(Err(ArticleError::Busy)) => {
                    if !self.pause(&mut pace, Setback::Limited).await {
                        return Outcome::Down;
                    }
                }
                Some(Err(ArticleError::Connection)) | None => {
                    if !self.pause(&mut pace, Setback::Failed).await {
                        return Outcome::Down;
                    }
                }
            }
        }
    }

    /// Sleeps before the next try. `false` when the tries (for failures) or the waiting budget (for
    /// pauses) are used up: the caller gives up on this provider.
    async fn pause(&self, pace: &mut Pace, why: Setback) -> bool {
        let delay = match why {
            Setback::Paused(retry_in) => {
                // Jitter, so the waiters do not all dial in the instant the pause ends.
                let delay = jittered(retry_in, 1024).saturating_add(Duration::from_millis(20));
                if pace.waited.saturating_add(delay) > pace.budget {
                    return false;
                }
                self.stats.waits.fetch_add(1, Ordering::Relaxed);
                delay
            }
            Setback::Failed => {
                pace.tries = pace.tries.saturating_add(1);
                if pace.tries >= self.cfg.attempts.max(1) {
                    return false;
                }
                self.stats.retries.fetch_add(1, Ordering::Relaxed);
                self.backoff(pace.tries)
            }
            // Costs no try and no sleep of its own: the pool's hold makes the next acquire say how
            // long to wait, and that wait is bounded by the budget. The count only guards a loop.
            Setback::Limited => {
                pace.limited = pace.limited.saturating_add(1);
                self.stats.retries.fetch_add(1, Ordering::Relaxed);
                return pace.limited <= MAX_LIMITED;
            }
        };
        pace.waited = pace.waited.saturating_add(delay);
        tokio::time::sleep(delay).await;
        true
    }

    /// Backoff before try number `attempt` (1-based after the first): base × 2^(attempt-1), plus up
    /// to half of that as jitter so retries from many articles do not arrive together.
    fn backoff(&self, attempt: usize) -> Duration {
        let shift = u32::try_from(attempt.saturating_sub(1)).unwrap_or(0).min(6);
        jittered(self.cfg.backoff.saturating_mul(2u32.saturating_pow(shift)), 512)
    }
}

/// What one article's fetch from one provider has spent so far.
struct Pace {
    /// Failed tries.
    tries: usize,
    /// "Try later" answers.
    limited: usize,
    /// Time slept so far.
    waited: Duration,
    /// Most that pauses may add up to.
    budget: Duration,
}

impl Pace {
    fn new(budget: Duration) -> Self {
        Pace { tries: 0, limited: 0, waited: Duration::ZERO, budget }
    }
}

/// Most "try later" answers one article takes before the provider is given up on, whatever the
/// budget (the budget is what normally ends it; this only stops a loop).
const MAX_LIMITED: usize = 32;

/// Why the next try has to wait.
enum Setback {
    /// The pool said to come back in this long.
    Paused(Duration),
    /// A connection failed or broke.
    Failed,
    /// The provider answered "try later".
    Limited,
}

/// `base` plus a random share of it, `r / over` with `r` in 0..=255: about half of `base` for 512,
/// a quarter for 1024.
fn jittered(base: Duration, over: u32) -> Duration {
    let [r] = crate::secrets::random_bytes::<1>();
    base.saturating_add(base.saturating_mul(u32::from(r)).checked_div(over).unwrap_or_default())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::usenet::mock::{Fault, MockDialer, MockServer};
    use crate::usenet::pool::PoolConfig;

    fn payload(seed: u8) -> Vec<u8> {
        (0..2000usize).map(|i| (i as u8).wrapping_mul(13).wrapping_add(seed)).collect()
    }

    fn slot(name: &str, s: &Arc<MockServer>, max: usize) -> ProviderSlot<MockDialer> {
        let cfg = PoolConfig {
            open_base: Duration::from_millis(80),
            busy_base: Duration::from_millis(80),
            ..PoolConfig::new(max)
        };
        ProviderSlot { name: name.into(), pool: Pool::new(MockDialer::new(s), cfg) }
    }

    fn fast() -> FetchConfig {
        FetchConfig {
            attempts: 3,
            backoff: Duration::from_millis(15),
            wait: Duration::from_millis(400),
            cache_bytes: 1 << 20,
        }
    }

    fn server(ids: &[&str]) -> Arc<MockServer> {
        let s = MockServer::new();
        for (i, id) in ids.iter().enumerate() {
            s.add_part(id, "f.bin", 100_000, (i as u32 + 1, 50), i as u64 * 2000, &payload(i as u8));
        }
        s
    }

    #[tokio::test]
    async fn fetches_decodes_and_caches() {
        let s = server(&["a@t"]);
        let f = Fetcher::new(vec![slot("p", &s, 2)], fast());
        let a = f.article("a@t", Priority::Blocking).await.unwrap();
        assert_eq!((a.part, a.begin, a.file_size, a.crc_verified), (1, 0, 100_000, true));
        assert_eq!(&a.data[..], &payload(0)[..]);
        let b = f.article("a@t", Priority::Blocking).await.unwrap();
        assert!(Arc::ptr_eq(&a, &b), "the second read is the cached value");
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), 1);
        assert_eq!(f.stats.cache_hits.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn identical_requests_share_one_download() {
        let s = server(&["a@t"]);
        let f = Fetcher::new(vec![slot("p", &s, 4)], fast());
        let mut tasks = Vec::new();
        for _ in 0..20 {
            let f = Arc::clone(&f);
            tasks.push(tokio::spawn(async move { f.article("a@t", Priority::Readahead).await.unwrap() }));
        }
        for t in tasks {
            assert_eq!(t.await.unwrap().data.len(), 2000);
        }
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_missing_article_falls_back_to_the_backup() {
        let primary = server(&[]);
        let backup = server(&["a@t"]);
        let f = Fetcher::new(vec![slot("main", &primary, 2), slot("backup", &backup, 2)], fast());
        assert_eq!(&f.article("a@t", Priority::Blocking).await.unwrap().data[..], &payload(0)[..]);
        assert_eq!(f.stats.retries.load(Ordering::Relaxed), 0, "a 430 is not retried");
    }

    #[tokio::test]
    async fn a_corrupt_copy_is_replaced_by_the_good_one() {
        let bad = MockServer::new();
        let mut enc = crate::usenet::yenc::encode("f.bin", 100_000, 1, Some(50), 0, &payload(0), 128);
        let at = enc.iter().position(|&b| b == b'\n').unwrap() + 2;
        let first = enc.get(at).copied().unwrap();
        enc[at] = first.wrapping_add(1); // damage the data; the checksum no longer matches
        bad.add_article("a@t", enc);
        let good = server(&["a@t"]);
        let f = Fetcher::new(vec![slot("bad", &bad, 2), slot("good", &good, 2)], fast());
        assert_eq!(&f.article("a@t", Priority::Blocking).await.unwrap().data[..], &payload(0)[..]);
    }

    #[tokio::test]
    async fn missing_everywhere_and_down_are_told_apart() {
        let a = server(&[]);
        let b = server(&[]);
        let f = Fetcher::new(vec![slot("a", &a, 2), slot("b", &b, 2)], fast());
        assert_eq!(f.article("x@t", Priority::Blocking).await.err(), Some(FetchError::Missing));

        let down = server(&["y@t"]);
        let p = slot("down", &down, 2);
        p.pool.dialer_for_test().fail.store(true, Ordering::SeqCst);
        let f = Fetcher::new(vec![p, slot("b", &b, 2)], fast());
        assert_eq!(f.article("y@t", Priority::Blocking).await.err(), Some(FetchError::Unavailable));
    }

    #[tokio::test]
    async fn a_dropped_connection_is_retried_on_a_fresh_one() {
        let s = server(&["a@t"]);
        s.fault("a@t", Fault::CutAfter(50));
        let f = Fetcher::new(vec![slot("p", &s, 2)], FetchConfig { backoff: Duration::from_millis(60), ..fast() });
        let healer = {
            let s = Arc::clone(&s);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(40)).await;
                s.clear_fault("a@t");
            })
        };
        assert_eq!(&f.article("a@t", Priority::Blocking).await.unwrap().data[..], &payload(0)[..]);
        healer.await.unwrap();
        assert!(f.stats.retries.load(Ordering::Relaxed) >= 1);
    }

    #[tokio::test]
    async fn a_rate_limit_is_waited_out_and_the_article_arrives() {
        let s = server(&["a@t"]);
        // The provider turns the first four requests away; more than `attempts`, since a limit
        // is paced by the waiting budget, not by the tries.
        s.limit_next(4, 502);
        let f = Fetcher::new(vec![slot("p", &s, 2)], FetchConfig { wait: Duration::from_secs(3), ..fast() });
        let a = f.article("a@t", Priority::Blocking).await.unwrap();
        assert_eq!(&a.data[..], &payload(0)[..]);
        assert!(f.stats.waits.load(Ordering::Relaxed) >= 1, "it waited for the hold to end");
        let pool = &f.snapshot().providers[0].pool;
        assert_eq!((pool.throttled >= 4, pool.breaker), (true, "closed"), "{pool:?}");
    }

    #[tokio::test]
    async fn a_limit_that_outlasts_the_budget_is_unavailable_not_missing() {
        let s = server(&["a@t"]);
        s.limit_next(1000, 502);
        let f = Fetcher::new(vec![slot("p", &s, 2)], FetchConfig { wait: Duration::from_millis(300), ..fast() });
        let started = std::time::Instant::now();
        assert_eq!(f.article("a@t", Priority::Blocking).await.err(), Some(FetchError::Unavailable));
        assert!(started.elapsed() < Duration::from_secs(2), "the budget ends the waiting: {:?}", started.elapsed());
        assert_eq!(f.stats.missing.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn a_prefetch_does_not_wait_for_a_pause() {
        let s = server(&["a@t"]);
        s.limit_next(1000, 502);
        let f = Fetcher::new(vec![slot("p", &s, 2)], fast());
        assert_eq!(f.article("a@t", Priority::Readahead).await.err(), Some(FetchError::Unavailable));
        assert_eq!(f.stats.waits.load(Ordering::Relaxed), 0, "the read that needs it will wait itself");
    }

    #[tokio::test]
    async fn an_open_breaker_is_waited_out_by_a_blocking_read() {
        let s = server(&["a@t"]);
        let cfg = PoolConfig { breaker_threshold: 1, open_base: Duration::from_millis(120), ..PoolConfig::new(2) };
        let pool = Pool::new(MockDialer::new(&s), cfg);
        pool.dialer_for_test().fail.store(true, Ordering::SeqCst);
        let f = Fetcher::new(
            vec![ProviderSlot { name: "p".into(), pool: Arc::clone(&pool) }],
            FetchConfig { wait: Duration::from_secs(2), ..fast() },
        );
        let healer = tokio::spawn({
            let pool = Arc::clone(&pool);
            async move {
                tokio::time::sleep(Duration::from_millis(40)).await;
                pool.dialer_for_test().fail.store(false, Ordering::SeqCst);
            }
        });
        let a = f.article("a@t", Priority::Blocking).await.unwrap();
        assert_eq!(a.data.len(), 2000);
        healer.await.unwrap();
        assert!(f.stats.waits.load(Ordering::Relaxed) >= 1);
        assert_eq!(pool.snapshot().breaker, "closed", "the probe went through");
    }

    #[tokio::test]
    async fn a_refused_login_is_not_waited_for() {
        let s = server(&["a@t"]);
        s.require_auth("u", "right");
        let mut d = MockDialer::new(&s);
        d.auth = Some(("u".into(), "wrong".into()));
        let pool = Pool::new(d, PoolConfig::new(2));
        let f = Fetcher::new(
            vec![ProviderSlot { name: "p".into(), pool }],
            FetchConfig { wait: Duration::from_secs(30), ..fast() },
        );
        let started = std::time::Instant::now();
        assert_eq!(f.article("a@t", Priority::Blocking).await.err(), Some(FetchError::Unavailable));
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn a_limited_primary_falls_back_to_the_backup_once_the_wait_is_spent() {
        let primary = server(&["a@t"]);
        primary.limit_next(1000, 502);
        let backup = server(&["a@t"]);
        let f = Fetcher::new(
            vec![slot("main", &primary, 2), slot("backup", &backup, 2)],
            FetchConfig { wait: Duration::from_millis(100), ..fast() },
        );
        assert_eq!(&f.article("a@t", Priority::Blocking).await.unwrap().data[..], &payload(0)[..]);
    }

    #[tokio::test]
    async fn a_cancelled_prefetch_frees_its_connection() {
        let s = server(&["a@t"]);
        s.fault("a@t", Fault::Stall);
        let slow = ProviderSlot {
            name: "p".into(),
            pool: Pool::new(
                {
                    let mut d = MockDialer::new(&s);
                    d.timeouts = crate::usenet::client::Timeouts {
                        status: Duration::from_secs(5),
                        stall: Duration::from_secs(5),
                    };
                    d
                },
                PoolConfig::new(1),
            ),
        };
        let f = Fetcher::new(vec![slow], fast());
        let waiter = tokio::spawn({
            let f = Arc::clone(&f);
            async move { f.article("a@t", Priority::Readahead).await }
        });
        tokio::time::sleep(Duration::from_millis(40)).await;
        f.cancel("a@t");
        assert_eq!(waiter.await.unwrap().err(), Some(FetchError::Unavailable));
        // The only connection slot is free again: another article can be fetched.
        s.add_part("b@t", "f.bin", 100, (1, 1), 0, &[7u8; 100]);
        let b =
            tokio::time::timeout(Duration::from_secs(2), f.article("b@t", Priority::Blocking)).await.unwrap().unwrap();
        assert_eq!(b.data.len(), 100);
    }

    #[tokio::test]
    async fn a_blocking_read_is_not_stuck_behind_a_prefetch_of_the_same_article() {
        let s = server(&["a@t"]);
        let f = Fetcher::new(vec![slot("p", &s, 2)], fast());
        let ahead = tokio::spawn({
            let f = Arc::clone(&f);
            async move { f.article("a@t", Priority::Readahead).await }
        });
        tokio::task::yield_now().await;
        let urgent = f.article("a@t", Priority::Blocking).await.unwrap();
        assert_eq!(urgent.data.len(), 2000);
        assert!(ahead.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn stat_asks_primaries_then_backups_and_tells_missing_from_unavailable() {
        let primary = server(&[]);
        let backup = server(&["a@t"]);
        let f = Fetcher::new(vec![slot("main", &primary, 2), slot("backup", &backup, 2)], fast());
        assert_eq!(f.stat("a@t").await, Ok(true), "the backup has it");
        assert_eq!(f.stat("nope@t").await, Ok(false), "430 everywhere");
        assert_eq!(backup.stats.bodies.load(Ordering::SeqCst), 0, "STAT downloads nothing");
        // A cached article counts without asking anyone.
        f.article("a@t", Priority::Blocking).await.unwrap();
        backup.fault("a@t", Fault::Missing);
        assert_eq!(f.stat("a@t").await, Ok(true));

        let down = server(&["y@t"]);
        let p = slot("down", &down, 2);
        p.pool.dialer_for_test().fail.store(true, Ordering::SeqCst);
        let g = Fetcher::new(vec![p, slot("b", &primary, 2)], fast());
        assert_eq!(g.stat("y@t").await, Err(FetchError::Unavailable));
        let h = Fetcher::new(vec![slot("b", &backup, 2), slot("c", &primary, 2)], fast());
        assert_eq!(h.stat("zzz@t").await, Ok(false));
    }

    /// Random faults on two providers: every article either arrives intact or is reported, and
    /// the connection caps hold throughout.
    #[tokio::test]
    async fn random_faults_never_corrupt_data_or_break_the_caps() {
        let ids: Vec<String> = (0..40).map(|i| format!("r{i}@t")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let a = server(&refs);
        let b = server(&refs);
        let mut s = 99u64;
        let mut rnd = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for id in &ids {
            for srv in [&a, &b] {
                match rnd() % 8 {
                    0 => srv.fault(id, Fault::Missing),
                    1 => srv.fault(id, Fault::CutAfter((rnd() % 200) as usize)),
                    2 => srv.fault(id, Fault::WrongCode),
                    _ => {}
                }
            }
        }
        let f = Fetcher::new(vec![slot("a", &a, 3), slot("b", &b, 2)], fast());
        let mut tasks = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            let f = Arc::clone(&f);
            let id = id.clone();
            tasks.push((i, tokio::spawn(async move { f.article(&id, Priority::Blocking).await })));
        }
        let (mut ok, mut failed) = (0, 0);
        for (i, t) in tasks {
            match t.await.unwrap() {
                Ok(art) => {
                    assert_eq!(&art.data[..], &payload(i as u8)[..], "article {i} arrived damaged");
                    ok += 1;
                }
                Err(_) => failed += 1,
            }
        }
        assert!(ok > 20, "ok {ok} failed {failed}");
        assert!(a.stats.peak.load(Ordering::SeqCst) <= 3 && b.stats.peak.load(Ordering::SeqCst) <= 2);
    }
}
