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
//! Each distinct article is fetched by one detached task, and by one only: a read that comes to wait
//! for an article a prefetch is on moves that prefetch up ([`Ticket`]) instead of downloading it a
//! second time. Only when an article a read waits for takes far longer than articles do is a second
//! copy asked for on another connection, and the first to arrive counts ([`Fetcher::overdue`]): a
//! segment needs all of its articles, so one slow connection would hold up the film. Once the task has its connection it completes into the cache even if every waiter
//! went away, and a connection is never left held by a suspended future. Before that, a fetch nobody
//! wants any more is dropped: when its last waiter leaves (a seek), or, for a prefetch, with
//! [`Fetcher::cancel`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::future::{Either, select};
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
    /// Asked only when the primaries lack an article.
    pub backup: bool,
    /// The data quota and what is used of it, when one is set.
    pub quota: Option<super::quota::QuotaSnapshot>,
}

/// What the fetcher knows of a provider besides its pool (docs/specs/streaming.md §37).
pub struct SlotPolicy {
    pub backup: bool,
    pub quota: Option<Arc<super::quota::Quota>>,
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
    /// Second copies asked for because the first took far too long.
    pub hedged: u64,
    /// What an article usually takes on its connection, in milliseconds.
    pub usual_article_ms: u64,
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
            cache_bytes: 1 << 30,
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
    pub hedged: AtomicU64,
    /// What an article usually takes on its connection, in microseconds; 0 before the first.
    usual_us: AtomicU64,
}

type Answer = Option<Result<Arc<Article>, FetchError>>;

struct Inflight {
    rx: watch::Receiver<Answer>,
    prio: Priority,
    generation: u64,
    abort: AbortHandle,
    ticket: Arc<Ticket>,
    /// Reads waiting for it.
    waiters: usize,
    /// It was asked for as a prefetch, so it is wanted without a waiter.
    prefetched: bool,
}

/// What a fetch and those who wait for it tell each other.
struct Ticket {
    /// A read waits for the article: it ranks as `Blocking` from now on.
    urgent: watch::Sender<bool>,
    /// When the fetch got its first connection.
    started: std::sync::OnceLock<Instant>,
    has_started: tokio::sync::Notify,
}

/// Soonest a second copy of an article is asked for, and how many times the usual time it must have
/// taken by then.
const HEDGE_MIN: Duration = Duration::from_secs(1);
const HEDGE_TIMES: u32 = 4;
/// No second copy while a provider's connections are busier than this, in thousandths: the line, not a
/// connection, is what is slow then.
const HEDGE_LOAD: usize = 750;

/// Longest an article that is no longer wanted may go on arriving. Stopping a transfer closes its
/// connection, and the next request then pays for a new one (TCP, TLS, login): more than the last half
/// of an article costs. The first half would hold up what is wanted now on a line that is full. One
/// that takes longer than this is stuck.
const TRANSFER: Duration = Duration::from_secs(2);

impl Ticket {
    fn new(prio: Priority) -> Arc<Self> {
        Arc::new(Ticket {
            urgent: watch::Sender::new(prio == Priority::Blocking),
            started: std::sync::OnceLock::new(),
            has_started: tokio::sync::Notify::new(),
        })
    }

    fn prio(&self) -> Priority {
        if *self.urgent.borrow() { Priority::Blocking } else { Priority::Readahead }
    }

    /// Resolves once a read waits for the article.
    async fn urgent(&self) {
        // The sender lives in this ticket, so the wait cannot fail.
        let _ = self.urgent.subscribe().wait_for(|u| *u).await;
    }

    /// Resolves once the fetch has its first connection.
    async fn begun(&self) -> Instant {
        loop {
            // Asked for before looking, so a start in between is not missed.
            let heard = self.has_started.notified();
            if let Some(at) = self.started.get() {
                return *at;
            }
            heard.await;
        }
    }

    fn start(&self) {
        self.started.get_or_init(Instant::now);
        self.has_started.notify_waiters();
    }

    /// Whether the article is worth waiting for though nobody wants it: at least half of the `usual`
    /// time is over.
    fn is_arriving(&self, usual: Duration) -> bool {
        let half = usual.checked_div(2).unwrap_or_default();
        self.started.get().map(Instant::elapsed).is_some_and(|t| t >= half && t < TRANSFER)
    }
}

/// A read waiting for an article; dropping it leaves the queue.
struct Waiter<D: Dialer> {
    fetcher: Arc<Fetcher<D>>,
    id: String,
    generation: u64,
    rx: watch::Receiver<Answer>,
    /// The fetch was running as a prefetch, which gives up sooner than a read does.
    was_prefetch: bool,
}

impl<D: Dialer> Waiter<D> {
    async fn answer(&mut self) -> Result<Arc<Article>, FetchError> {
        // An error: the task was stopped (a cancelled prefetch) or died.
        let answer = self.rx.wait_for(Option::is_some).await.ok().and_then(|a| a.clone());
        answer.unwrap_or(Err(FetchError::Unavailable))
    }
}

impl<D: Dialer> Drop for Waiter<D> {
    fn drop(&mut self) {
        let mut map = lock(&self.fetcher.inflight);
        let Some(e) = map.get_mut(&self.id).filter(|e| e.generation == self.generation) else { return };
        e.waiters = e.waiters.saturating_sub(1);
        // The last one left (the viewer sought elsewhere).
        let unwanted = e.waiters == 0 && (e.prio == Priority::Blocking || !e.prefetched);
        if unwanted
            && !e.ticket.is_arriving(self.fetcher.usual())
            && let Some(e) = map.remove(&self.id)
        {
            e.abort.abort();
        }
    }
}

/// Articles held on this machine (offline copies), read before any provider is asked.
pub trait LocalArticles: Send + Sync {
    /// Whether `id` is held, without reading it.
    fn has(&self, id: &str) -> bool;
    /// The article, when it is held and reads. Blocks.
    fn read(&self, id: &str) -> Option<Article>;
}

pub struct Fetcher<D: Dialer> {
    local: std::sync::OnceLock<Arc<dyn LocalArticles>>,
    providers: Vec<ProviderSlot<D>>,
    cache: ByteLru<Article>,
    inflight: Mutex<HashMap<String, Inflight>>,
    next_generation: AtomicU64,
    cfg: FetchConfig,
    pub stats: FetchStats,
    /// The cap on what is downloaded from the providers (docs/specs/streaming.md §36); off by default.
    pub throttle: super::throttle::Throttle,
    /// Per provider, in the order of `providers`: backup or primary, and its quota. Unset: every
    /// provider is a primary asked in order, as before.
    policy: std::sync::OnceLock<Vec<SlotPolicy>>,
    /// Rotates which of two equally busy primaries goes first.
    rotation: std::sync::atomic::AtomicUsize,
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
            local: std::sync::OnceLock::new(),
            providers,
            cache: ByteLru::new(cfg.cache_bytes),
            inflight: Mutex::new(HashMap::new()),
            next_generation: AtomicU64::new(1),
            cfg,
            stats: FetchStats::default(),
            throttle: super::throttle::Throttle::new(),
            policy: std::sync::OnceLock::new(),
            rotation: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// Where articles held on this machine are. Once, at build.
    pub fn set_local(&self, local: Arc<dyn LocalArticles>) {
        let _ = self.local.set(local);
    }

    /// An article for an offline copy: from the providers at prefetch priority, past the cache,
    /// which belongs to what is being played.
    pub async fn download(&self, id: &str) -> Result<Arc<Article>, FetchError> {
        match self.cache.get(id) {
            Some(a) => Ok(a),
            None => {
                let got = self.fetch_uncached(id, &Ticket::new(Priority::Readahead)).await;
                if got.is_ok() {
                    self.stats.fetched.fetch_add(1, Ordering::Relaxed);
                }
                got
            }
        }
    }

    pub fn has_providers(&self) -> bool {
        !self.providers.is_empty()
    }

    /// How much of `ids` is held on this machine: `all`, `part` or `none`. Reads no file.
    pub async fn on_disk(&self, ids: Arc<Vec<String>>) -> &'static str {
        let Some(local) = self.local.get().map(Arc::clone) else { return "none" };
        // Every look hashes the id, and a large film has tens of thousands.
        let held = tokio::task::spawn_blocking(move || {
            let mut looks = ids.iter().map(|id| local.has(id));
            let first = looks.next()?;
            Some(if looks.any(|has| has != first) {
                "part"
            } else if first {
                "all"
            } else {
                "none"
            })
        });
        held.await.ok().flatten().unwrap_or("none")
    }

    async fn read_local(&self, id: &str) -> Option<Arc<Article>> {
        let local = Arc::clone(self.local.get().filter(|l| l.has(id))?);
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || local.read(&id)).await.ok().flatten().map(Arc::new)
    }

    /// Tells the fetcher which providers are backups and what their quotas are. Once, at build.
    pub fn set_policy(&self, policy: Vec<SlotPolicy>) {
        let _ = self.policy.set(policy);
    }

    /// What each provider with a quota has counted: name, bytes, when its period began.
    pub fn usage(&self) -> Vec<(String, u64, i64)> {
        self.providers
            .iter()
            .zip(self.policy())
            .filter_map(|(s, p)| p.quota.as_ref().map(|q| (s.name.clone(), q.usage())))
            .map(|(name, (used, started))| (name, used, started))
            .collect()
    }

    /// Takes counts from a registry that is being replaced, so a rebuild does not forget them.
    pub fn restore_usage(&self, from: &[(String, u64, i64)]) {
        for (slot, p) in self.providers.iter().zip(self.policy()) {
            if let (Some(q), Some((_, used, started))) = (&p.quota, from.iter().find(|(n, _, _)| *n == slot.name)) {
                q.restore(*used, *started);
            }
        }
    }

    /// Takes a changed limit or period for a provider that already has a quota.
    pub fn reconfigure_quota(&self, name: &str, limit_bytes: u64, period_s: i64) {
        for (slot, p) in self.providers.iter().zip(self.policy()) {
            if slot.name == name
                && let Some(q) = &p.quota
            {
                q.reconfigure(limit_bytes, period_s);
            }
        }
    }

    pub fn policy(&self) -> &[SlotPolicy] {
        self.policy.get().map_or(&[], Vec::as_slice)
    }

    /// The order in which providers are asked for one article. Primaries that still have room come
    /// first, the less busy first (equal ones take turns), then the backups. A primary near its quota
    /// goes last, and one whose quota is spent is left out. Without a policy: the order given.
    fn plan(&self) -> Vec<usize> {
        let n = self.providers.len();
        let policy = self.policy();
        if policy.len() != n {
            return (0..n).collect();
        }
        let now = crate::now();
        let turn = self.rotation.fetch_add(1, Ordering::Relaxed).checked_rem(n).unwrap_or(0);
        let (mut primaries, mut backups, mut last) = (Vec::new(), Vec::new(), Vec::new());
        for (i, (slot, p)) in self.providers.iter().zip(policy).enumerate() {
            let standing = p.quota.as_ref().map_or(super::quota::Standing::Open, |q| q.standing(now));
            match standing {
                super::quota::Standing::Spent => {}
                super::quota::Standing::Near => last.push(i),
                super::quota::Standing::Open if p.backup => backups.push(i),
                super::quota::Standing::Open => {
                    let rotated = i.saturating_add(n).saturating_sub(turn).checked_rem(n).unwrap_or(0);
                    primaries.push((slot.pool.load_permille(), rotated, i));
                }
            }
        }
        primaries.sort_unstable();
        primaries.into_iter().map(|(_, _, i)| i).chain(backups).chain(last).collect()
    }

    /// Closes connections nobody has used for a while ([`Pool::reap`]).
    pub fn reap(&self) {
        self.providers.iter().for_each(|p| p.pool.reap());
    }

    /// The providers' pools and the fetcher's own counters.
    pub fn snapshot(&self) -> FetchSnapshot {
        let n = |c: &AtomicU64| c.load(Ordering::Relaxed);
        FetchSnapshot {
            providers: self
                .providers
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let policy = self.policy().get(i);
                    ProviderSnapshot {
                        name: p.name.clone(),
                        pool: p.pool.snapshot(),
                        backup: policy.is_some_and(|x| x.backup),
                        quota: policy.and_then(|x| x.quota.as_ref()).and_then(|q| q.snapshot(crate::now())),
                    }
                })
                .collect(),
            cache_hits: n(&self.stats.cache_hits),
            fetched: n(&self.stats.fetched),
            joined: n(&self.stats.joined),
            missing: n(&self.stats.missing),
            unavailable: n(&self.stats.unavailable),
            retries: n(&self.stats.retries),
            waits: n(&self.stats.waits),
            hedged: n(&self.stats.hedged),
            usual_article_ms: n(&self.stats.usual_us) / 1000,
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
            self.join_or_start(id, Priority::Readahead, false);
        }
    }

    /// Whether some provider has `id` (`STAT`), asking primaries before backups. `Ok(false)` only when
    /// every provider answered that it has not; a provider that could not be asked and no other
    /// having it is `Unavailable`. A cached article counts as present.
    pub async fn stat(&self, id: &str) -> Result<bool, FetchError> {
        if self.cache.contains(id) || self.local.get().is_some_and(|l| l.has(id)) {
            return Ok(true);
        }
        self.stat_providers(id).await
    }

    /// [`Self::stat`] without looking in the cache: whether the providers have it now, for a check
    /// of what is stored there (the NZB library's availability).
    pub async fn stat_providers(&self, id: &str) -> Result<bool, FetchError> {
        let mut unavailable = false;
        let order = self.plan();
        if order.is_empty() && !self.providers.is_empty() {
            // Every provider's quota is spent: nobody could be asked, which is not "missing".
            return Err(FetchError::Unavailable);
        }
        for slot in order.iter().filter_map(|i| self.providers.get(*i)) {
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
        let mut first = self.waiter(id, prio);
        let answer = first.answer().await;
        // A prefetch does not wait for a paused provider, and may have given up (or been stopped) just
        // before this read moved it up: the read then asks for itself.
        if first.was_prefetch && prio == Priority::Blocking && matches!(answer, Err(FetchError::Unavailable)) {
            return self.waiter(id, prio).answer().await;
        }
        answer
    }

    /// Joins the fetch of `id`, or starts it, as one who waits for the article.
    fn waiter(self: &Arc<Self>, id: &str, prio: Priority) -> Waiter<D> {
        let (rx, generation, was_prefetch) = self.join_or_start(id, prio, true);
        Waiter { fetcher: Arc::clone(self), id: id.to_owned(), generation, rx, was_prefetch }
    }

    /// Stops the background fetch of `id` if nobody is blocked on it (a prefetch the player no
    /// longer needs after a seek). An article that has mostly arrived goes on into the cache.
    pub fn cancel(&self, id: &str) {
        let mut map = lock(&self.inflight);
        if map.get(id).is_some_and(|e| e.prio == Priority::Readahead && !e.ticket.is_arriving(self.usual()))
            && let Some(e) = map.remove(id)
        {
            e.abort.abort();
        }
    }

    /// The answer to come, the fetch's generation, and whether it was a prefetch until now. `waits`:
    /// the caller is a [`Waiter`].
    fn join_or_start(self: &Arc<Self>, id: &str, prio: Priority, waits: bool) -> (watch::Receiver<Answer>, u64, bool) {
        let mut map = lock(&self.inflight);
        // One that has its answer is on its way out of the map: a failure is not handed out again.
        if let Some(e) = map.get_mut(id).filter(|e| e.rx.borrow().is_none()) {
            self.stats.joined.fetch_add(1, Ordering::Relaxed);
            let was_prefetch = e.prio == Priority::Readahead;
            if prio == Priority::Blocking && was_prefetch {
                e.prio = Priority::Blocking;
                e.ticket.urgent.send_replace(true);
            }
            e.waiters = e.waiters.saturating_add(usize::from(waits));
            e.prefetched |= !waits;
            return (e.rx.clone(), e.generation, was_prefetch);
        }
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = watch::channel(None);
        let me = Arc::clone(self);
        let task_id = id.to_owned();
        let ticket = Ticket::new(prio);
        let task_ticket = Arc::clone(&ticket);
        let handle = tokio::spawn(async move {
            let _remove = Remove { fetcher: Arc::clone(&me), id: task_id.clone(), generation };
            let (result, local) = match me.read_local(&task_id).await {
                Some(a) => (Ok(a), true),
                None => (me.fetch_hedged(&task_id, &task_ticket).await, false),
            };
            match &result {
                Ok(a) => {
                    if !local {
                        me.stats.fetched.fetch_add(1, Ordering::Relaxed);
                    }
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
        let entry = Inflight {
            rx: rx.clone(),
            prio,
            generation,
            abort: handle.abort_handle(),
            ticket,
            waiters: usize::from(waits),
            prefetched: !waits,
        };
        map.insert(id.to_owned(), entry);
        (rx, generation, false)
    }

    /// [`Self::fetch_uncached`], with a second try beside the first when that is [`Self::overdue`].
    async fn fetch_hedged(&self, id: &str, ticket: &Ticket) -> Result<Arc<Article>, FetchError> {
        let first = std::pin::pin!(self.fetch_uncached(id, ticket));
        let first = match select(first, std::pin::pin!(self.overdue(ticket))).await {
            Either::Left((answer, _)) => return answer,
            Either::Right(((), first)) => first,
        };
        self.stats.hedged.fetch_add(1, Ordering::Relaxed);
        let urgent = Ticket::new(Priority::Blocking);
        let second = std::pin::pin!(self.fetch_uncached(id, &urgent));
        // Whichever has it first; the other is dropped, and the slow connection with it. A failure
        // leaves the word to the other.
        match select(first, second).await {
            Either::Left((Ok(a), _)) | Either::Right((Ok(a), _)) => Ok(a),
            Either::Left((Err(_), second)) => second.await,
            Either::Right((Err(_), first)) => first.await,
        }
    }

    /// Resolves when a read waits for the article, its transfer has taken [`HEDGE_TIMES`] as long as one
    /// usually does, and there are connections to spare.
    async fn overdue(&self, ticket: &Ticket) {
        ticket.urgent().await;
        let begun = ticket.begun().await;
        loop {
            let patience = self.usual().saturating_mul(HEDGE_TIMES).max(HEDGE_MIN);
            let left = patience.saturating_sub(begun.elapsed());
            if left.is_zero() && self.providers.iter().any(|p| p.pool.load_permille() < HEDGE_LOAD) {
                return;
            }
            tokio::time::sleep(left.max(Duration::from_millis(100))).await;
        }
    }

    /// What an article usually takes on its connection; zero before the first.
    fn usual(&self) -> Duration {
        Duration::from_micros(self.stats.usual_us.load(Ordering::Relaxed))
    }

    /// Keeps what an article usually takes: a moving average over about eight.
    fn took(&self, took: Duration) {
        let took = u64::try_from(took.as_micros()).unwrap_or(u64::MAX).max(1);
        let _ = self.stats.usual_us.try_update(Ordering::Relaxed, Ordering::Relaxed, |old| {
            Some(if old == 0 { took } else { old.saturating_sub(old / 8).saturating_add(took / 8) })
        });
    }

    async fn fetch_uncached(&self, id: &str, ticket: &Ticket) -> Result<Arc<Article>, FetchError> {
        let mut unavailable = false;
        let order = self.plan();
        if order.is_empty() && !self.providers.is_empty() {
            return Err(FetchError::Unavailable);
        }
        for i in order {
            let Some(slot) = self.providers.get(i) else { continue };
            match self.try_provider(slot, i, id, ticket).await {
                Outcome::Got(a) => return Ok(a),
                Outcome::NotThere => {}
                Outcome::Down => unavailable = true,
            }
        }
        Err(if unavailable { FetchError::Unavailable } else { FetchError::Missing })
    }

    async fn try_provider(&self, slot: &ProviderSlot<D>, index: usize, id: &str, ticket: &Ticket) -> Outcome {
        let mut pace = Pace::new(Duration::ZERO);
        loop {
            let acquired = slot.pool.acquire_until_urgent(ticket.prio(), ticket.urgent()).await;
            // Only a read somebody waits for waits out a pause; a prefetch may have become one.
            if ticket.prio() == Priority::Blocking {
                pace.budget = self.cfg.wait;
            }
            let mut lease = match acquired {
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
            ticket.start();
            let asked = Instant::now();
            let answer = lease.bodies(&[id], 1).await.pop();
            drop(lease);
            match answer {
                Some(Ok(raw)) => {
                    self.took(asked.elapsed());
                    // The cap is on what came down the wire, so it counts the encoded article.
                    self.throttle.take(raw.len()).await;
                    if let Some(q) = self.policy().get(index).and_then(|p| p.quota.as_ref()) {
                        q.add(raw.len(), crate::now());
                    }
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
                // Too large to keep: unusable from here, but the provider is fine.
                Some(Err(ArticleError::NotFound | ArticleError::TooLarge)) => return Outcome::NotThere,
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
    async fn a_bandwidth_cap_slows_what_comes_down_and_lifting_it_does_not() {
        let ids = ["a@t", "b@t", "c@t", "d@t", "e@t"];
        let s = server(&ids);
        let f = Fetcher::new(vec![slot("p", &s, 2)], fast());
        // About 10 kB of articles at 8 kB/s with a second of burst: the last ones wait.
        f.throttle.set_rate(8000);
        let start = std::time::Instant::now();
        for id in ids {
            f.article(id, Priority::Blocking).await.unwrap();
        }
        assert!(start.elapsed() >= Duration::from_millis(200), "{:?}", start.elapsed());
        f.throttle.set_rate(0);
        let again = server(&ids);
        let g = Fetcher::new(vec![slot("p", &again, 2)], fast());
        let start = std::time::Instant::now();
        for id in ids {
            g.article(id, Priority::Blocking).await.unwrap();
        }
        assert!(start.elapsed() < Duration::from_millis(200), "no cap, no wait: {:?}", start.elapsed());
    }

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("m{i}@t")).collect()
    }

    fn open_policy(backup: bool) -> SlotPolicy {
        SlotPolicy { backup, quota: None }
    }

    #[tokio::test]
    async fn two_primaries_share_the_fetches_and_a_backup_waits_for_a_miss() {
        let all = ids(24);
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let (a, b, backup) = (server(&refs), server(&refs), server(&refs));
        let f = Fetcher::new(vec![slot("a", &a, 2), slot("b", &b, 2), slot("backup", &backup, 2)], fast());
        f.set_policy(vec![open_policy(false), open_policy(false), open_policy(true)]);
        for id in &all {
            f.article(id, Priority::Blocking).await.unwrap();
        }
        let (na, nb) = (a.stats.bodies.load(Ordering::SeqCst), b.stats.bodies.load(Ordering::SeqCst));
        assert_eq!(na + nb, 24);
        assert!(na >= 6 && nb >= 6, "both primaries did their share: {na} and {nb}");
        assert_eq!(backup.stats.bodies.load(Ordering::SeqCst), 0, "the backup was not asked");
    }

    #[tokio::test]
    async fn without_a_policy_the_order_is_the_order_given() {
        let all = ids(6);
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let (a, b) = (server(&refs), server(&refs));
        let f = Fetcher::new(vec![slot("a", &a, 2), slot("b", &b, 2)], fast());
        for id in &all {
            f.article(id, Priority::Blocking).await.unwrap();
        }
        assert_eq!((a.stats.bodies.load(Ordering::SeqCst), b.stats.bodies.load(Ordering::SeqCst)), (6, 0));
    }

    #[tokio::test]
    async fn a_provider_near_its_quota_is_last_and_a_spent_one_is_not_asked() {
        use crate::usenet::quota::{Quota, QuotaConfig};
        let all = ids(8);
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let (a, b) = (server(&refs), server(&refs));
        let f = Fetcher::new(vec![slot("a", &a, 2), slot("b", &b, 2)], fast());
        let now = crate::now();
        let quota = |limit, used| {
            Arc::new(Quota::new(QuotaConfig { limit_bytes: limit, period_s: 86_400, used_bytes: used, started: now }))
        };
        let near = quota(1000, 950);
        f.set_policy(vec![
            SlotPolicy { backup: false, quota: Some(Arc::clone(&near)) },
            SlotPolicy { backup: false, quota: Some(quota(1_000_000, 0)) },
        ]);
        // b has a roomy quota; what it serves is counted.
        let counted = &f.policy()[1];
        for id in all.iter().take(2) {
            f.article(id, Priority::Blocking).await.unwrap();
        }
        assert_eq!(a.stats.bodies.load(Ordering::SeqCst), 0, "near its quota, a is the last resort");
        assert!(counted.quota.as_ref().is_some_and(|q| q.usage().0 > 0), "what came down was counted");
        // Spent: b is no longer asked, a (near) still is, and when both are spent nobody is.
        counted.quota.as_ref().unwrap().restore(1_000_000, now);
        f.article(&all[2], Priority::Blocking).await.unwrap();
        assert_eq!(b.stats.bodies.load(Ordering::SeqCst), 2);
        assert_eq!(a.stats.bodies.load(Ordering::SeqCst), 1);
        near.restore(1000, now);
        assert_eq!(f.article(&all[3], Priority::Blocking).await.err(), Some(FetchError::Unavailable));
        assert_eq!(f.stat(&all[3]).await, Err(FetchError::Unavailable), "a spent provider is not a missing article");
        let shown = f.snapshot();
        assert_eq!(shown.providers[0].quota.as_ref().map(|q| q.standing), Some("spent"));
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

    /// Articles of 4.3 MB once broke every connection and paused the provider.
    #[tokio::test]
    async fn large_articles_arrive_and_one_too_large_does_not_pause_the_provider() {
        use crate::usenet::client::MAX_BODY;
        let s = MockServer::new();
        let large: Vec<u8> = (0..4_400_000usize).map(|i| (i as u8).wrapping_mul(31)).collect();
        s.add_part("large@t", "f.bin", 4_400_000, (1, 1), 0, &large);
        s.add_article("over@t", vec![b'a'; MAX_BODY + 10]);
        let f = Fetcher::new(vec![slot("p", &s, 1)], fast());
        assert_eq!(&f.article("large@t", Priority::Blocking).await.unwrap().data[..], &large[..]);
        // Misses are not cached: each read asks the provider again, over the same connection.
        for _ in 0..8 {
            assert_eq!(f.article("over@t", Priority::Blocking).await.err(), Some(FetchError::Missing));
        }
        let pool = &f.snapshot().providers[0].pool;
        assert_eq!((pool.breaker, pool.broken_returns, pool.dials_ok), ("closed", 0, 1), "{pool:?}");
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
        // An article that may be arriving is not thrown away; one that takes this long is stuck.
        f.cancel("a@t");
        assert_eq!(f.snapshot().in_flight, 1);
        tokio::time::sleep(TRANSFER).await;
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
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), 1, "and it is downloaded once");
    }

    /// One connection of three is kept for reads; prefetches queue for the other two.
    #[tokio::test]
    async fn a_read_moves_a_queued_prefetch_up_instead_of_fetching_it_twice() {
        let all = ids(12);
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let s = server(&refs);
        *s.body_delay.lock().unwrap() = Duration::from_millis(60);
        let f = Fetcher::new(vec![slot("p", &s, 3)], fast());
        for id in &all {
            f.prefetch(id);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        let started = std::time::Instant::now();
        f.article(&all[11], Priority::Blocking).await.unwrap();
        assert!(started.elapsed() < Duration::from_millis(150), "it jumped the queue: {:?}", started.elapsed());
        while f.snapshot().in_flight > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), 12, "every article came once");
    }

    #[tokio::test]
    async fn a_read_that_is_given_up_leaves_the_queue_but_not_a_running_download() {
        let all = ids(6);
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let s = server(&refs);
        *s.body_delay.lock().unwrap() = Duration::from_millis(60);
        let f = Fetcher::new(vec![slot("p", &s, 1)], fast());
        let reads = futures_util::future::join_all(all.iter().map(|id| f.article(id, Priority::Blocking)));
        assert!(tokio::time::timeout(Duration::from_millis(20), reads).await.is_err(), "sought elsewhere");
        assert_eq!(f.snapshot().in_flight, 1, "only the one on the wire goes on");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), 1);
        assert_eq!(f.snapshot().cache_entries, 1);
        // Another waiter keeps it alive, and a prefetch needs none.
        let one = f.article(&all[4], Priority::Readahead);
        let two = f.article(&all[4], Priority::Readahead);
        let _ = tokio::time::timeout(Duration::from_millis(1), one).await;
        assert!(two.await.is_ok());
    }

    /// One connection in two crawls: its article is asked for again elsewhere, once.
    #[tokio::test]
    async fn an_article_that_takes_far_too_long_is_asked_for_again() {
        use crate::usenet::mock::Line;
        let all = ids(6);
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let s = server(&refs);
        // About 0.1 s for an article, 2 s on every second connection.
        s.set_line(Line { round_trip: Duration::ZERO, per_connection: 20_000, shared: u64::MAX, slow_one_in: 2 });
        let mut patient = MockDialer::new(&s);
        patient.timeouts = crate::usenet::client::Timeouts::default();
        let slot = ProviderSlot { name: "p".into(), pool: Pool::new(patient, PoolConfig::new(4)) };
        let f = Fetcher::new(vec![slot], fast());
        let started = std::time::Instant::now();
        let reads = futures_util::future::join_all(refs[..2].iter().map(|id| f.article(id, Priority::Blocking)));
        assert!(reads.await.iter().all(Result::is_ok));
        assert!(started.elapsed() < Duration::from_millis(1800), "{:?}", started.elapsed());
        let shown = f.snapshot();
        assert_eq!((shown.hedged, shown.in_flight, shown.providers[0].pool.in_use), (1, 0, 0), "{shown:?}");
        assert!(shown.usual_article_ms >= 50, "{shown:?}");
    }

    #[tokio::test]
    async fn a_read_that_joins_a_prefetch_waits_out_a_pause_the_prefetch_would_not() {
        let s = server(&["a@t"]);
        s.limit_next(2, 502);
        let f = Fetcher::new(vec![slot("p", &s, 2)], FetchConfig { wait: Duration::from_secs(3), ..fast() });
        f.prefetch("a@t");
        assert_eq!(f.article("a@t", Priority::Blocking).await.unwrap().data.len(), 2000);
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
