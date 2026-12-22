//! A pool of connections to one provider (docs/specs/streaming.md §6.2).
//!
//! - The number of open connections never exceeds `max_connections` (a semaphore).
//! - `Readahead` requests cannot take the last `reserve` connections, so a read the player is
//!   waiting for (`Blocking`) never queues behind prefetching.
//! - Idle connections are reused and dropped when stale or broken.
//! - A circuit breaker stops dialing a provider that keeps failing: it opens after repeated
//!   failures (at once on a login refusal), stays open for a growing time, then lets exactly one
//!   probe through. Failures that arrive while it is open change nothing, so a burst of broken
//!   connections costs one pause, not a doubling per connection.
//! - A provider that answers "try later" (a connection or rate limit: 400/502/503) puts the pool's
//!   *dialing* on hold for a growing time. Idle connections keep being reused, and callers learn
//!   how long to wait ([`PoolError::Open`]) instead of hammering a server that said stop.
//! - Every pause is logged once, with its reason, and the reason stays in the snapshot.

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::client::{ArticleError, ClientError, Connection};

/// Opens connections to one provider.
pub trait Dialer: Send + Sync + 'static {
    type Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static;
    fn dial(&self) -> impl Future<Output = Result<Connection<Self::Stream>, ClientError>> + Send;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// A read the player is waiting for.
    Blocking,
    /// Prefetching ahead of the playhead, and background work.
    Readahead,
}

#[derive(Debug, Clone, Copy)]
pub struct PoolConfig {
    pub max_connections: usize,
    /// Connections only `Blocking` requests may use (clamped below `max_connections`).
    pub reserve: usize,
    pub idle_timeout: Duration,
    /// Consecutive failures that open the breaker.
    pub breaker_threshold: u32,
    /// First pause after repeated failures; doubles each time up to `open_max`.
    pub open_base: Duration,
    /// First hold on new connections after a "try later" answer; doubles with each one in a row up
    /// to `open_max`. Short: a connection limit usually fades within seconds, once the server has
    /// noticed that the connections predatarr dropped are gone.
    pub busy_base: Duration,
    pub open_max: Duration,
    /// First pause after a refused login (a wrong password does not mend itself quickly).
    pub auth_base: Duration,
}

impl PoolConfig {
    pub fn new(max_connections: usize) -> Self {
        PoolConfig {
            max_connections,
            reserve: (max_connections / 4).max(1),
            idle_timeout: Duration::from_secs(60),
            breaker_threshold: 5,
            open_base: Duration::from_secs(5),
            busy_base: Duration::from_secs(2),
            open_max: Duration::from_secs(120),
            auth_base: Duration::from_secs(60),
        }
    }
}

/// How long a caller is told to wait while a probe is in flight.
const PROBE_WAIT: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PoolError {
    /// The provider is not being asked right now (breaker open, or dialing on hold after a "try
    /// later" answer); `retry_in` is when a try is worth making.
    #[error("provider is paused after repeated failures or a connection limit")]
    Open { retry_in: Duration },
    #[error("could not open a connection: {0}")]
    Dial(ClientError),
}

#[derive(Clone, Copy)]
enum State {
    Closed,
    Open {
        until: Instant,
    },
    /// One probe is in flight.
    HalfOpen,
}

/// What a failure says about the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// A connection broke or could not be made: opens the breaker after `breaker_threshold`.
    Failed,
    /// The login was refused: opens the breaker at once, for longer.
    Auth,
}

struct Breaker {
    state: State,
    failures: u32,
    backoff: Duration,
}

impl Breaker {
    fn new(cfg: &PoolConfig) -> Self {
        Breaker { state: State::Closed, failures: 0, backoff: cfg.open_base }
    }

    /// `Ok(true)` = this caller is the probe.
    fn admit(&mut self, now: Instant) -> Result<bool, PoolError> {
        match self.state {
            State::Closed => Ok(false),
            State::Open { until } if now < until => {
                Err(PoolError::Open { retry_in: until.saturating_duration_since(now) })
            }
            State::Open { .. } => {
                self.state = State::HalfOpen;
                Ok(true)
            }
            State::HalfOpen => Err(PoolError::Open { retry_in: PROBE_WAIT }),
        }
    }

    /// `true` when this success closed a breaker that was probing.
    fn success(&mut self, cfg: &PoolConfig) -> bool {
        match self.state {
            // A request that was already running when the breaker opened does not close it: the
            // pause is over only when a probe has gone through.
            State::Open { .. } => false,
            State::HalfOpen => {
                self.state = State::Closed;
                self.failures = 0;
                self.backoff = cfg.open_base;
                true
            }
            State::Closed => {
                self.failures = 0;
                self.backoff = cfg.open_base;
                false
            }
        }
    }

    /// The pause that began with this failure, if it opened the breaker.
    fn failure(&mut self, now: Instant, cfg: &PoolConfig, why: Why) -> Option<Duration> {
        self.failures = self.failures.saturating_add(1);
        if matches!(self.state, State::Open { .. }) {
            return None; // already paused: more failures of the same trouble add nothing
        }
        if why == Why::Auth || self.failures >= cfg.breaker_threshold || matches!(self.state, State::HalfOpen) {
            if why == Why::Auth {
                self.backoff = self.backoff.max(cfg.auth_base);
            }
            let wait = self.backoff;
            self.state = State::Open { until: now.checked_add(wait).unwrap_or(now) };
            self.backoff = self.backoff.saturating_mul(2).min(cfg.open_max.max(cfg.auth_base));
            return Some(wait);
        }
        None
    }

    /// The probe went away without an outcome (its future was dropped): allow the next one.
    fn probe_cancelled(&mut self, now: Instant) {
        if matches!(self.state, State::HalfOpen) {
            self.state = State::Open { until: now };
        }
    }
}

/// Dialing is on hold while a provider's "try later" answer is fresh.
struct Hold {
    until: Option<Instant>,
    /// The next hold's length; doubles with every hold, drops back after a good dial.
    backoff: Duration,
}

pub struct Pool<D: Dialer> {
    /// The provider's name, for the log.
    name: String,
    dialer: D,
    cfg: PoolConfig,
    all: Arc<Semaphore>,
    ahead: Arc<Semaphore>,
    idle: Mutex<Vec<(Instant, Connection<D::Stream>)>>,
    breaker: Mutex<Breaker>,
    hold: Mutex<Hold>,
    stats: PoolStats,
}

/// What a pool has done since it was built, for the diagnostics endpoint.
#[derive(Default)]
struct PoolStats {
    dials_ok: AtomicU64,
    dials_failed: AtomicU64,
    reused: AtomicU64,
    /// Connections that came back broken (an I/O error, a timeout, a cut body).
    broken_returns: AtomicU64,
    /// Connections dropped mid-request because the work was cancelled.
    cancelled_returns: AtomicU64,
    /// "Try later" answers (400/502/503) to a dial or a request.
    throttled: AtomicU64,
    /// (unix seconds, error text) of the latest failed dial or broken connection.
    last_error: Mutex<Option<(i64, String)>>,
}

/// A pool's state, as the AI API shows it. Error texts carry no credentials.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PoolSnapshot {
    pub max_connections: usize,
    /// Connections only blocking reads may use.
    pub reserve: usize,
    pub in_use: usize,
    pub idle: usize,
    /// `closed`, `open` or `half_open`.
    pub breaker: &'static str,
    /// While open: milliseconds until one probe is allowed.
    pub breaker_retry_in_ms: Option<u64>,
    pub consecutive_failures: u32,
    pub dials_ok: u64,
    pub dials_failed: u64,
    pub reused: u64,
    pub broken_returns: u64,
    pub cancelled_returns: u64,
    /// How often the provider answered "try later" (a connection or rate limit).
    pub throttled: u64,
    /// While new connections wait for a "try later" answer to fade: milliseconds left.
    pub dial_hold_retry_in_ms: Option<u64>,
    pub last_error: Option<PoolLastError>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PoolLastError {
    pub at: i64,
    pub error: String,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<D: Dialer> Pool<D> {
    pub fn new(dialer: D, cfg: PoolConfig) -> Arc<Self> {
        Self::named("provider", dialer, cfg)
    }

    /// A pool whose pauses are logged under `name` (the provider's name in the settings).
    pub fn named(name: &str, dialer: D, cfg: PoolConfig) -> Arc<Self> {
        let max = cfg.max_connections.max(1);
        let cfg = PoolConfig { max_connections: max, reserve: cfg.reserve.min(max.saturating_sub(1)), ..cfg };
        Arc::new(Pool {
            name: name.to_owned(),
            dialer,
            all: Arc::new(Semaphore::new(max)),
            ahead: Arc::new(Semaphore::new(max.saturating_sub(cfg.reserve).max(1))),
            idle: Mutex::new(Vec::new()),
            breaker: Mutex::new(Breaker::new(&cfg)),
            hold: Mutex::new(Hold { until: None, backoff: cfg.busy_base }),
            stats: PoolStats::default(),
            cfg,
        })
    }

    /// A connection for one piece of work. Waits for a free slot; fails at once, saying how long to
    /// wait, while the breaker is open or dialing is on hold (an idle connection is still handed
    /// out then). Dropping the returned future cancels the wait.
    pub async fn acquire(self: &Arc<Self>, prio: Priority) -> Result<Lease<D>, PoolError> {
        self.acquire_until_urgent(prio, std::future::pending()).await
    }

    /// [`Self::acquire`], where `Readahead` work stops queueing behind other read-ahead once `urgent`
    /// resolves: the player has come to wait for it.
    pub async fn acquire_until_urgent(
        self: &Arc<Self>,
        prio: Priority,
        urgent: impl Future<Output = ()>,
    ) -> Result<Lease<D>, PoolError> {
        let is_probe = lock(&self.breaker).admit(Instant::now())?;
        // A probe that is cancelled before it has an outcome must release its role.
        let mut probe = ProbeGuard { pool: self, armed: is_probe };

        let gone = || PoolError::Open { retry_in: Duration::ZERO };
        let ahead = match prio {
            Priority::Readahead => tokio::select! {
                permit = Arc::clone(&self.ahead).acquire_owned() => Some(permit.map_err(|_| gone())?),
                () = urgent => None,
            },
            Priority::Blocking => None,
        };
        let permit = Arc::clone(&self.all).acquire_owned().await.map_err(|_| gone())?;

        let reused = self.take_idle();
        let conn = match reused {
            Some(c) => {
                self.stats.reused.fetch_add(1, Ordering::Relaxed);
                c
            }
            None => {
                if let Some(retry_in) = self.dial_hold(Instant::now()) {
                    return Err(PoolError::Open { retry_in });
                }
                match self.dialer.dial().await {
                    Ok(c) => {
                        self.stats.dials_ok.fetch_add(1, Ordering::Relaxed);
                        c
                    }
                    Err(e) => {
                        self.stats.dials_failed.fetch_add(1, Ordering::Relaxed);
                        self.note(e.to_string());
                        if let ClientError::Busy(code) = e {
                            // The server answered: this says nothing about its health. Dialing waits;
                            // the probe role (if this was the probe) goes to the next caller.
                            self.limited(code);
                        } else {
                            probe.armed = false;
                            self.failed(if e == ClientError::Auth { Why::Auth } else { Why::Failed }, &e.to_string());
                        }
                        return Err(PoolError::Dial(e));
                    }
                }
            }
        };
        probe.armed = false;
        Ok(Lease { pool: Arc::clone(self), conn: Some(conn), _permits: (permit, ahead) })
    }

    /// Remembers the latest trouble for the diagnostics.
    fn note(&self, text: String) {
        *lock(&self.stats.last_error) = Some((crate::now(), text));
    }

    /// How long dialing is still on hold, if it is.
    fn dial_hold(&self, now: Instant) -> Option<Duration> {
        lock(&self.hold).until.map(|u| u.saturating_duration_since(now)).filter(|d| !d.is_zero())
    }

    /// The server answered "try later": new connections wait, for longer each time in a row.
    fn limited(&self, code: u16) {
        self.stats.throttled.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        let mut hold = lock(&self.hold);
        if hold.until.is_some_and(|u| now < u) {
            return; // the same limit, seen by another connection: one hold, not a doubling each
        }
        let wait = hold.backoff;
        hold.until = now.checked_add(wait);
        hold.backoff = wait.saturating_mul(2).min(self.cfg.open_max);
        drop(hold);
        tracing::warn!(
            provider = %self.name,
            status = code,
            wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
            "usenet provider answered try later (connection or rate limit): new connections wait"
        );
    }

    /// A connection could not be made or broke: counts toward (or, for a refused login, opens) the
    /// breaker, and the pause it starts is logged.
    fn failed(&self, why: Why, error: &str) {
        let paused = lock(&self.breaker).failure(Instant::now(), &self.cfg, why);
        if let Some(wait) = paused {
            tracing::warn!(
                provider = %self.name,
                pause_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                reason = error,
                "usenet provider paused after repeated failures"
            );
            crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::UsenetPaused));
        }
    }

    /// A request went through on a connection: the provider serves again, so the next limit starts
    /// from the short hold (a dial that works but whose requests are turned away does not).
    fn worked(&self) {
        lock(&self.hold).backoff = self.cfg.busy_base;
        if lock(&self.breaker).success(&self.cfg) {
            tracing::info!(provider = %self.name, "usenet provider answers again");
            crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::UsenetBack));
        }
    }

    fn take_idle(&self) -> Option<Connection<D::Stream>> {
        let mut idle = lock(&self.idle);
        while let Some((since, mut conn)) = idle.pop() {
            if !conn.is_broken() && since.elapsed() < self.cfg.idle_timeout && !conn.has_gone() {
                return Some(conn);
            }
        }
        None
    }

    /// How busy the pool is, in thousandths of its connections (a closed breaker is not looked at:
    /// the fetcher still asks, and a pause answers for itself).
    pub fn load_permille(&self) -> usize {
        let max = self.cfg.max_connections.max(1);
        let in_use = max.saturating_sub(self.all.available_permits());
        in_use.saturating_mul(1000).checked_div(max).unwrap_or(0)
    }

    /// The pool's state and counters.
    pub fn snapshot(&self) -> PoolSnapshot {
        let now = Instant::now();
        let (breaker, retry, failures) = {
            let b = lock(&self.breaker);
            match b.state {
                State::Closed => ("closed", None, b.failures),
                State::Open { until } => (
                    "open",
                    Some(u64::try_from(until.saturating_duration_since(now).as_millis()).unwrap_or(u64::MAX)),
                    b.failures,
                ),
                State::HalfOpen => ("half_open", None, b.failures),
            }
        };
        let s = &self.stats;
        PoolSnapshot {
            max_connections: self.cfg.max_connections,
            reserve: self.cfg.reserve,
            in_use: self.cfg.max_connections.saturating_sub(self.all.available_permits()),
            idle: self.idle_count(),
            breaker,
            breaker_retry_in_ms: retry,
            consecutive_failures: failures,
            dials_ok: s.dials_ok.load(Ordering::Relaxed),
            dials_failed: s.dials_failed.load(Ordering::Relaxed),
            reused: s.reused.load(Ordering::Relaxed),
            broken_returns: s.broken_returns.load(Ordering::Relaxed),
            cancelled_returns: s.cancelled_returns.load(Ordering::Relaxed),
            throttled: s.throttled.load(Ordering::Relaxed),
            dial_hold_retry_in_ms: self.dial_hold(now).map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
            last_error: lock(&s.last_error).clone().map(|(at, error)| PoolLastError { at, error }),
        }
    }

    /// Idle connections kept right now.
    pub fn idle_count(&self) -> usize {
        lock(&self.idle).len()
    }

    /// Drops idle connections that waited longer than the idle timeout: they count against the
    /// account's limit, which a downloader may share.
    pub fn reap(&self) {
        let timeout = self.cfg.idle_timeout;
        lock(&self.idle).retain(|(since, c)| !c.is_broken() && since.elapsed() < timeout);
    }

    /// Whether the breaker is open or probing.
    pub fn is_open(&self) -> bool {
        !matches!(lock(&self.breaker).state, State::Closed)
    }
}

/// Releases the half-open probe role when `acquire` is cancelled before it has an outcome.
struct ProbeGuard<'a, D: Dialer> {
    pool: &'a Pool<D>,
    armed: bool,
}

impl<D: Dialer> Drop for ProbeGuard<'_, D> {
    fn drop(&mut self) {
        if self.armed {
            lock(&self.pool.breaker).probe_cancelled(Instant::now());
        }
    }
}

/// A connection on loan. Returned to the pool when dropped (or discarded when broken).
pub struct Lease<D: Dialer> {
    pool: Arc<Pool<D>>,
    conn: Option<Connection<D::Stream>>,
    _permits: (OwnedSemaphorePermit, Option<OwnedSemaphorePermit>),
}

impl<D: Dialer> Lease<D> {
    pub async fn bodies(&mut self, ids: &[&str], depth: usize) -> Vec<Result<Vec<u8>, ArticleError>> {
        match self.conn.as_mut() {
            Some(c) => c.bodies(ids, depth).await,
            None => ids.iter().map(|_| Err(ArticleError::Connection)).collect(),
        }
    }

    pub async fn stat(&mut self, id: &str) -> Result<bool, ClientError> {
        match self.conn.as_mut() {
            Some(c) => c.stat(id).await,
            None => Err(ClientError::Protocol("no connection")),
        }
    }

    pub async fn date(&mut self) -> Result<(), ClientError> {
        match self.conn.as_mut() {
            Some(c) => c.date().await,
            None => Err(ClientError::Protocol("no connection")),
        }
    }
}

impl<D: Dialer> Drop for Lease<D> {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else { return };
        let now = Instant::now();
        if conn.is_busy() {
            // The work was cancelled with a request on the wire: the connection cannot be reused,
            // but that says nothing about the provider.
            self.pool.stats.cancelled_returns.fetch_add(1, Ordering::Relaxed);
            // If this lease was the half-open probe, nobody will report its outcome: let the next
            // request probe instead of refusing everything for good.
            lock(&self.pool.breaker).probe_cancelled(now);
            return;
        }
        if conn.is_broken() {
            self.pool.stats.broken_returns.fetch_add(1, Ordering::Relaxed);
            let cause = conn.cause().map_or_else(|| "connection broke".to_owned(), ToString::to_string);
            self.pool.note(cause.clone());
            if let Some(ClientError::Busy(code)) = conn.cause() {
                // A limit, not a failure: dialing waits, the breaker is left alone (a probe goes on
                // to the next caller).
                self.pool.limited(*code);
                lock(&self.pool.breaker).probe_cancelled(now);
            } else {
                self.pool.failed(Why::Failed, &cause);
            }
            return;
        }
        self.pool.worked();
        let mut idle = lock(&self.pool.idle);
        if idle.len() < self.pool.cfg.max_connections {
            idle.push((now, conn));
        }
    }
}

#[cfg(test)]
impl<D: Dialer> Pool<D> {
    /// The dialer, for tests that flip its failure switch.
    pub fn dialer_for_test(&self) -> &D {
        &self.dialer
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::usenet::mock::{Fault, MockDialer, MockServer};

    fn pool(server: &Arc<MockServer>, cfg: PoolConfig) -> Arc<Pool<MockDialer>> {
        Pool::new(MockDialer::new(server), cfg)
    }

    fn quick(max: usize) -> PoolConfig {
        PoolConfig {
            open_base: Duration::from_millis(60),
            open_max: Duration::from_millis(240),
            ..PoolConfig::new(max)
        }
    }

    #[tokio::test]
    async fn an_idle_connection_the_server_closed_is_not_handed_out() {
        let s = MockServer::new();
        let p = pool(&s, quick(4));
        let mut lease = p.acquire(Priority::Blocking).await.unwrap();
        lease.date().await.unwrap();
        drop(lease);
        s.close_idle();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(p.idle_count(), 1);
        let mut lease = p.acquire(Priority::Blocking).await.unwrap();
        lease.date().await.unwrap();
        let shown = p.snapshot();
        assert_eq!((shown.dials_ok, shown.reused, shown.broken_returns), (2, 0, 0), "{shown:?}");
    }

    #[tokio::test]
    async fn a_returned_connection_is_reused() {
        let s = MockServer::new();
        let p = pool(&s, quick(4));
        drop(p.acquire(Priority::Blocking).await.unwrap());
        assert_eq!(p.idle_count(), 1);
        drop(p.acquire(Priority::Blocking).await.unwrap());
        assert_eq!(s.stats.accepted.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_connection_cap_holds_under_load() {
        let s = MockServer::new();
        let p = pool(&s, quick(3));
        let mut tasks = Vec::new();
        for _ in 0..12 {
            let p = Arc::clone(&p);
            tasks.push(tokio::spawn(async move {
                let l = p.acquire(Priority::Blocking).await.unwrap();
                tokio::time::sleep(Duration::from_millis(15)).await;
                drop(l);
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        assert!(s.stats.peak.load(Ordering::SeqCst) <= 3, "peak {}", s.stats.peak.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn readahead_cannot_take_the_reserved_connection() {
        let s = MockServer::new();
        let p = pool(&s, PoolConfig { reserve: 1, ..quick(2) });
        let first = p.acquire(Priority::Readahead).await.unwrap();
        // The second readahead has to wait: one connection is kept for blocking reads.
        let second = tokio::time::timeout(Duration::from_millis(60), p.acquire(Priority::Readahead)).await;
        assert!(second.is_err(), "readahead was starved of the reserve");
        // A blocking read gets it at once.
        let urgent = tokio::time::timeout(Duration::from_millis(60), p.acquire(Priority::Blocking)).await;
        assert!(urgent.is_ok());
        drop(first);
    }

    #[tokio::test]
    async fn repeated_dial_failures_open_the_breaker_then_one_probe_closes_it() {
        let s = MockServer::new();
        let p = pool(&s, PoolConfig { breaker_threshold: 3, ..quick(4) });
        p.dialer.fail.store(true, Ordering::SeqCst);
        for _ in 0..3 {
            assert!(matches!(p.acquire(Priority::Blocking).await, Err(PoolError::Dial(_))));
        }
        assert!(p.is_open());
        let refused = p.acquire(Priority::Blocking).await.err();
        assert!(
            matches!(refused, Some(PoolError::Open { retry_in }) if retry_in > Duration::ZERO),
            "no dialing while open"
        );
        p.dialer.fail.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(80)).await;
        // Half-open: the probe goes through, and a concurrent request is still refused.
        *p.dialer.delay.lock().unwrap() = Duration::from_millis(40);
        let probe = tokio::spawn({
            let p = Arc::clone(&p);
            async move { p.acquire(Priority::Blocking).await.map(drop) }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(matches!(p.acquire(Priority::Blocking).await.err(), Some(PoolError::Open { .. })));
        probe.await.unwrap().unwrap();
        assert!(!p.is_open(), "a good probe closes the breaker");
    }

    #[tokio::test]
    async fn a_burst_of_broken_connections_is_one_pause_not_a_doubling_each() {
        let s = MockServer::new();
        s.add_part("a@t", "f", 100, (1, 1), 0, &[1u8; 100]);
        s.fault("a@t", Fault::CutAfter(20));
        let cfg = PoolConfig {
            breaker_threshold: 2,
            open_base: Duration::from_millis(200),
            open_max: Duration::from_secs(10),
            ..quick(8)
        };
        let p = pool(&s, cfg);
        let mut leases = Vec::new();
        for _ in 0..6 {
            leases.push(p.acquire(Priority::Blocking).await.unwrap());
        }
        for mut l in leases {
            assert_eq!(l.bodies(&["a@t"], 1).await[0], Err(ArticleError::Connection));
        }
        let snap = p.snapshot();
        assert_eq!((snap.breaker, snap.broken_returns), ("open", 6));
        // Six failures made one pause of the base length; with a doubling each it would be seconds.
        assert!(snap.breaker_retry_in_ms.is_some_and(|ms| ms <= 200), "{:?}", snap.breaker_retry_in_ms);
        let cause = snap.last_error.expect("the cause is kept").error;
        assert!(cause.contains("i/o error"), "{cause}");
    }

    #[tokio::test]
    async fn a_request_that_was_running_when_the_breaker_opened_does_not_close_it() {
        let s = MockServer::new();
        s.add_part("a@t", "f", 100, (1, 1), 0, &[1u8; 100]);
        let p = pool(&s, PoolConfig { breaker_threshold: 1, ..quick(4) });
        let mut survivor = p.acquire(Priority::Blocking).await.unwrap();
        p.dialer.fail.store(true, Ordering::SeqCst);
        assert!(p.acquire(Priority::Blocking).await.is_err());
        assert!(p.is_open());
        assert!(survivor.bodies(&["a@t"], 1).await[0].is_ok());
        drop(survivor);
        assert!(p.is_open(), "only a probe ends the pause");
    }

    #[tokio::test]
    async fn a_connection_limit_holds_dialing_but_idle_connections_keep_working() {
        let s = MockServer::new();
        s.add_part("a@t", "f", 100, (1, 1), 0, &[1u8; 100]);
        let p = pool(&s, PoolConfig { busy_base: Duration::from_millis(120), ..quick(4) });
        // One connection is open and idle; then the server starts turning new ones away.
        drop(p.acquire(Priority::Blocking).await.unwrap());
        s.cap_connections(1);
        let mut held = p.acquire(Priority::Blocking).await.unwrap(); // the idle one
        let refused = p.acquire(Priority::Blocking).await.err();
        assert_eq!(refused, Some(PoolError::Dial(ClientError::Busy(502))));
        assert!(!p.is_open(), "a limit is not a failure: the breaker stays closed");
        // New dials wait now: the answer says how long, and no further connection is attempted.
        let attempts = s.stats.accepted.load(Ordering::SeqCst);
        let waiting = p.acquire(Priority::Blocking).await.err();
        assert!(matches!(waiting, Some(PoolError::Open { retry_in }) if retry_in <= Duration::from_millis(120)));
        assert_eq!(s.stats.accepted.load(Ordering::SeqCst), attempts, "the server was left alone");
        let snap = p.snapshot();
        assert_eq!(snap.throttled, 1);
        assert!(snap.dial_hold_retry_in_ms.is_some());
        assert!(snap.last_error.is_some_and(|e| e.error.contains("502")));
        // The connection that was open still serves.
        assert!(held.bodies(&["a@t"], 1).await[0].is_ok());
        drop(held);
        let again = p.acquire(Priority::Blocking).await.unwrap();
        drop(again);
        // The limit lifts: after the hold, a dial works again and the hold's growth starts over.
        s.cap_connections(0);
        tokio::time::sleep(Duration::from_millis(140)).await;
        let a = p.acquire(Priority::Blocking).await.unwrap();
        let b = p.acquire(Priority::Blocking).await.unwrap();
        assert!(p.snapshot().dial_hold_retry_in_ms.is_none());
        drop((a, b));
    }

    #[tokio::test]
    async fn a_try_later_answer_to_a_request_holds_dialing_and_counts_no_failure() {
        let s = MockServer::new();
        s.add_part("a@t", "f", 100, (1, 1), 0, &[1u8; 100]);
        let p = pool(&s, PoolConfig { breaker_threshold: 1, busy_base: Duration::from_millis(100), ..quick(4) });
        s.limit_next(1, 400);
        let mut l = p.acquire(Priority::Blocking).await.unwrap();
        assert_eq!(l.bodies(&["a@t"], 1).await[0], Err(ArticleError::Busy));
        drop(l);
        let snap = p.snapshot();
        assert_eq!((snap.breaker, snap.throttled, snap.broken_returns), ("closed", 1, 1));
        assert!(matches!(p.acquire(Priority::Blocking).await.err(), Some(PoolError::Open { .. })));
        tokio::time::sleep(Duration::from_millis(130)).await;
        let mut l = p.acquire(Priority::Blocking).await.unwrap();
        assert!(l.bodies(&["a@t"], 1).await[0].is_ok());
    }

    #[tokio::test]
    async fn the_hold_grows_with_each_limit_in_a_row() {
        let s = MockServer::new();
        s.cap_connections(1);
        let held_conn = {
            let p0 = pool(&s, quick(4));
            p0.acquire(Priority::Blocking).await.unwrap() // takes the one allowed connection
        };
        let p = pool(
            &s,
            PoolConfig { busy_base: Duration::from_millis(50), open_max: Duration::from_millis(400), ..quick(4) },
        );
        assert!(matches!(p.acquire(Priority::Blocking).await, Err(PoolError::Dial(ClientError::Busy(_)))));
        let first = p.snapshot().dial_hold_retry_in_ms.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(matches!(p.acquire(Priority::Blocking).await, Err(PoolError::Dial(ClientError::Busy(_)))));
        let second = p.snapshot().dial_hold_retry_in_ms.unwrap();
        assert!(first <= 50 && second > first && second <= 100, "{first} then {second}");
        drop(held_conn);
    }

    #[tokio::test]
    async fn a_refused_login_opens_the_breaker_at_once() {
        let s = MockServer::new();
        s.require_auth("u", "right");
        let mut d = MockDialer::new(&s);
        d.auth = Some(("u".into(), "wrong".into()));
        let p = Pool::new(d, quick(4));
        assert_eq!(p.acquire(Priority::Blocking).await.err(), Some(PoolError::Dial(ClientError::Auth)));
        let paused = p.acquire(Priority::Blocking).await.err();
        assert!(
            matches!(paused, Some(PoolError::Open { retry_in }) if retry_in > Duration::from_secs(30)),
            "a wrong password is retried rarely: {paused:?}"
        );
    }

    #[tokio::test]
    async fn a_cancelled_probe_does_not_wedge_the_breaker() {
        let s = MockServer::new();
        let p = pool(&s, PoolConfig { breaker_threshold: 1, ..quick(4) });
        p.dialer.fail.store(true, Ordering::SeqCst);
        assert!(p.acquire(Priority::Blocking).await.is_err());
        p.dialer.fail.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(80)).await;
        *p.dialer.delay.lock().unwrap() = Duration::from_millis(200);
        // The probe starts dialing and is cancelled by the timeout.
        assert!(tokio::time::timeout(Duration::from_millis(20), p.acquire(Priority::Blocking)).await.is_err());
        *p.dialer.delay.lock().unwrap() = Duration::ZERO;
        assert!(p.acquire(Priority::Blocking).await.is_ok(), "the next request is allowed to probe");
    }

    #[tokio::test]
    async fn broken_connections_are_not_kept() {
        let s = MockServer::new();
        s.add_part("a@t", "f", 100, (1, 1), 0, &[1u8; 100]);
        s.fault("a@t", Fault::CutAfter(30));
        let p = pool(&s, quick(2));
        let mut l = p.acquire(Priority::Blocking).await.unwrap();
        assert_eq!(l.bodies(&["a@t"], 1).await[0], Err(ArticleError::Connection));
        drop(l);
        assert_eq!(p.idle_count(), 0);
        s.clear_fault("a@t");
        let mut l = p.acquire(Priority::Blocking).await.unwrap();
        assert!(l.bodies(&["a@t"], 1).await[0].is_ok());
        assert_eq!(s.stats.accepted.load(Ordering::SeqCst), 2, "a fresh connection replaced the broken one");
    }

    #[tokio::test]
    async fn stale_idle_connections_are_dropped() {
        let s = MockServer::new();
        let p = pool(&s, PoolConfig { idle_timeout: Duration::from_millis(30), ..quick(2) });
        drop(p.acquire(Priority::Blocking).await.unwrap());
        tokio::time::sleep(Duration::from_millis(60)).await;
        drop(p.acquire(Priority::Blocking).await.unwrap());
        assert_eq!(s.stats.accepted.load(Ordering::SeqCst), 2);
        tokio::time::sleep(Duration::from_millis(60)).await;
        p.reap();
        assert_eq!(p.idle_count(), 0);
    }

    #[tokio::test]
    async fn a_probe_cancelled_with_a_request_on_the_wire_does_not_wedge_the_breaker() {
        let s = MockServer::new();
        let p = pool(&s, PoolConfig { breaker_threshold: 1, ..quick(4) });
        p.dialer.fail.store(true, Ordering::SeqCst);
        assert!(p.acquire(Priority::Blocking).await.is_err());
        p.dialer.fail.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(80)).await;
        // The probe dials fine, then its BODY is cancelled while the article never comes.
        s.fault("a@t", Fault::Stall);
        let mut probe = p.acquire(Priority::Blocking).await.unwrap();
        let _ = tokio::time::timeout(Duration::from_millis(20), probe.bodies(&["a@t"], 1)).await;
        drop(probe);
        assert_eq!(p.snapshot().breaker, "open", "not stuck half-open");
        tokio::time::sleep(Duration::from_millis(5)).await;
        s.clear_fault("a@t");
        assert!(p.acquire(Priority::Blocking).await.is_ok(), "the next request may probe");
    }

    #[tokio::test]
    async fn the_snapshot_counts_dials_reuse_breakage_and_the_breaker() {
        let s = MockServer::new();
        s.add_part("a@t", "f", 100, (1, 1), 0, &[1u8; 100]);
        let p = pool(&s, PoolConfig { breaker_threshold: 2, ..quick(3) });
        let fresh = p.snapshot();
        assert_eq!((fresh.max_connections, fresh.in_use, fresh.idle, fresh.breaker), (3, 0, 0, "closed"));
        assert_eq!((fresh.dials_ok, fresh.dials_failed, fresh.reused), (0, 0, 0));
        assert!(fresh.last_error.is_none());

        let mut l = p.acquire(Priority::Blocking).await.unwrap();
        assert_eq!((p.snapshot().in_use, p.snapshot().dials_ok), (1, 1));
        assert!(l.bodies(&["a@t"], 1).await[0].is_ok());
        drop(l);
        let after = p.snapshot();
        assert_eq!((after.in_use, after.idle), (0, 1));
        drop(p.acquire(Priority::Blocking).await.unwrap());
        assert_eq!(p.snapshot().reused, 1);

        // A cut connection comes back broken.
        s.fault("a@t", Fault::CutAfter(20));
        let mut l = p.acquire(Priority::Blocking).await.unwrap();
        let _ = l.bodies(&["a@t"], 1).await;
        drop(l);
        assert_eq!(p.snapshot().broken_returns, 1);
        s.clear_fault("a@t");

        // A request cancelled on the wire is counted apart.
        s.fault("a@t", Fault::Stall);
        let mut l = p.acquire(Priority::Blocking).await.unwrap();
        let _ = tokio::time::timeout(Duration::from_millis(20), l.bodies(&["a@t"], 1)).await;
        drop(l);
        assert_eq!(p.snapshot().cancelled_returns, 1);

        // Failed dials: the count, the last error with its time, and the open breaker.
        let q = pool(&s, PoolConfig { breaker_threshold: 2, ..quick(3) });
        q.dialer.fail.store(true, Ordering::SeqCst);
        for _ in 0..2 {
            assert!(q.acquire(Priority::Blocking).await.is_err());
        }
        let open = q.snapshot();
        assert_eq!(open.breaker, "open");
        assert!(open.breaker_retry_in_ms.is_some_and(|ms| ms > 0 && ms <= 60));
        assert!(open.dials_failed >= 2 && open.consecutive_failures >= 2);
        let err = open.last_error.unwrap();
        assert!(err.error.contains("i/o error") && err.at > 0, "{err:?}");
    }
}
