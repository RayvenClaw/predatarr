//! Fetching decoded articles (docs/specs/streaming.md §6.2): cache, coalescing of identical
//! requests, provider failover and retries.
//!
//! The ladder for one article: for each provider (primaries before backups) up to `attempts`
//! tries on fresh connections with jittered backoff for connection errors; a `430` or an article
//! that fails its checksum goes straight to the next provider. If no provider has it, the result
//! is `Missing` (nobody has it) or `Unavailable` (some provider could not be asked).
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
    /// Decoded bytes kept in the cache.
    pub cache_bytes: usize,
}

impl Default for FetchConfig {
    fn default() -> Self {
        FetchConfig { attempts: 3, backoff: Duration::from_millis(200), cache_bytes: 256 << 20 }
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
            for attempt in 0..self.cfg.attempts.max(1) {
                if attempt > 0 {
                    self.stats.retries.fetch_add(1, Ordering::Relaxed);
                    tokio::time::sleep(self.backoff(attempt)).await;
                }
                let mut lease = match slot.pool.acquire(Priority::Blocking).await {
                    Ok(l) => l,
                    Err(PoolError::Open | PoolError::Dial(ClientError::Auth)) => break,
                    Err(PoolError::Dial(_)) => continue,
                };
                match lease.stat(id).await {
                    Ok(true) => return Ok(true),
                    Ok(false) => {
                        answered = true;
                        break;
                    }
                    Err(_) => {}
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
        let mut down = false;
        for attempt in 0..self.cfg.attempts.max(1) {
            if attempt > 0 {
                self.stats.retries.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(self.backoff(attempt)).await;
            }
            let mut lease = match slot.pool.acquire(prio).await {
                Ok(l) => l,
                // Breaker open or login refused: retrying now would not help.
                Err(PoolError::Open | PoolError::Dial(ClientError::Auth)) => return Outcome::Down,
                Err(PoolError::Dial(_)) => {
                    down = true;
                    continue;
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
                Some(Err(ArticleError::Connection)) | None => down = true,
            }
        }
        if down { Outcome::Down } else { Outcome::NotThere }
    }

    /// Backoff before try number `attempt` (1-based after the first): base × 2^(attempt-1), plus up
    /// to half of that as jitter so retries from many articles do not arrive together.
    fn backoff(&self, attempt: usize) -> Duration {
        let shift = u32::try_from(attempt.saturating_sub(1)).unwrap_or(0).min(6);
        let base = self.cfg.backoff.saturating_mul(2u32.saturating_pow(shift));
        let [r] = crate::secrets::random_bytes::<1>();
        base.saturating_add(base.saturating_mul(u32::from(r)).checked_div(512).unwrap_or_default())
    }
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
        let cfg = PoolConfig { open_base: Duration::from_millis(80), ..PoolConfig::new(max) };
        ProviderSlot { name: name.into(), pool: Pool::new(MockDialer::new(s), cfg) }
    }

    fn fast() -> FetchConfig {
        FetchConfig { attempts: 3, backoff: Duration::from_millis(15), cache_bytes: 1 << 20 }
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
