//! A pool of connections to one provider (docs/specs/streaming.md §6.2).
//!
//! - The number of open connections never exceeds `max_connections` (a semaphore).
//! - `Readahead` requests cannot take the last `reserve` connections, so a read the player is
//!   waiting for (`Blocking`) never queues behind prefetching.
//! - Idle connections are reused and dropped when stale or broken.
//! - A circuit breaker stops dialing a provider that keeps failing: it opens after repeated
//!   failures (at once on a login refusal), stays open for a growing time, then lets exactly one
//!   probe through.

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
    /// First open period; doubles on each re-open up to `open_max`.
    pub open_base: Duration,
    pub open_max: Duration,
}

impl PoolConfig {
    pub fn new(max_connections: usize) -> Self {
        PoolConfig {
            max_connections,
            reserve: (max_connections / 4).max(1),
            idle_timeout: Duration::from_secs(20),
            breaker_threshold: 5,
            open_base: Duration::from_secs(30),
            open_max: Duration::from_secs(300),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PoolError {
    /// The breaker is open: the provider is not being asked right now.
    #[error("provider is temporarily disabled after repeated failures")]
    Open,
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
            State::Open { until } if now < until => Err(PoolError::Open),
            State::Open { .. } => {
                self.state = State::HalfOpen;
                Ok(true)
            }
            State::HalfOpen => Err(PoolError::Open),
        }
    }

    fn success(&mut self, cfg: &PoolConfig) {
        self.state = State::Closed;
        self.failures = 0;
        self.backoff = cfg.open_base;
    }

    fn failure(&mut self, now: Instant, cfg: &PoolConfig, fatal: bool) {
        self.failures = self.failures.saturating_add(1);
        if fatal || self.failures >= cfg.breaker_threshold || matches!(self.state, State::HalfOpen) {
            self.state = State::Open { until: now.checked_add(self.backoff).unwrap_or(now) };
            self.backoff = self.backoff.saturating_mul(2).min(cfg.open_max);
        }
    }

    /// The probe went away without an outcome (its future was dropped): allow the next one.
    fn probe_cancelled(&mut self, now: Instant) {
        if matches!(self.state, State::HalfOpen) {
            self.state = State::Open { until: now };
        }
    }
}

pub struct Pool<D: Dialer> {
    dialer: D,
    cfg: PoolConfig,
    all: Arc<Semaphore>,
    ahead: Arc<Semaphore>,
    idle: Mutex<Vec<(Instant, Connection<D::Stream>)>>,
    breaker: Mutex<Breaker>,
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
    /// (unix seconds, error text) of the latest failed dial.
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
        let max = cfg.max_connections.max(1);
        let cfg = PoolConfig { max_connections: max, reserve: cfg.reserve.min(max.saturating_sub(1)), ..cfg };
        Arc::new(Pool {
            dialer,
            all: Arc::new(Semaphore::new(max)),
            ahead: Arc::new(Semaphore::new(max.saturating_sub(cfg.reserve).max(1))),
            idle: Mutex::new(Vec::new()),
            breaker: Mutex::new(Breaker::new(&cfg)),
            stats: PoolStats::default(),
            cfg,
        })
    }

    /// A connection for one piece of work. Waits for a free slot; fails at once while the breaker
    /// is open. Dropping the returned future cancels the wait.
    pub async fn acquire(self: &Arc<Self>, prio: Priority) -> Result<Lease<D>, PoolError> {
        let is_probe = lock(&self.breaker).admit(Instant::now())?;
        // A probe that is cancelled before it has an outcome must release its role.
        let mut probe = ProbeGuard { pool: self, armed: is_probe };

        let ahead = match prio {
            Priority::Readahead => Some(Arc::clone(&self.ahead).acquire_owned().await.map_err(|_| PoolError::Open)?),
            Priority::Blocking => None,
        };
        let permit = Arc::clone(&self.all).acquire_owned().await.map_err(|_| PoolError::Open)?;

        let reused = self.take_idle();
        let conn = match reused {
            Some(c) => {
                self.stats.reused.fetch_add(1, Ordering::Relaxed);
                c
            }
            None => match self.dialer.dial().await {
                Ok(c) => {
                    self.stats.dials_ok.fetch_add(1, Ordering::Relaxed);
                    c
                }
                Err(e) => {
                    probe.armed = false;
                    self.stats.dials_failed.fetch_add(1, Ordering::Relaxed);
                    *lock(&self.stats.last_error) = Some((crate::now(), e.to_string()));
                    lock(&self.breaker).failure(Instant::now(), &self.cfg, matches!(e, ClientError::Auth));
                    return Err(PoolError::Dial(e));
                }
            },
        };
        probe.armed = false;
        Ok(Lease { pool: Arc::clone(self), conn: Some(conn), _permits: (permit, ahead) })
    }

    fn take_idle(&self) -> Option<Connection<D::Stream>> {
        let mut idle = lock(&self.idle);
        while let Some((since, conn)) = idle.pop() {
            if !conn.is_broken() && since.elapsed() < self.cfg.idle_timeout {
                return Some(conn);
            }
        }
        None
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
            last_error: lock(&s.last_error).clone().map(|(at, error)| PoolLastError { at, error }),
        }
    }

    /// Idle connections kept right now.
    pub fn idle_count(&self) -> usize {
        lock(&self.idle).len()
    }

    /// Drops idle connections that waited longer than the idle timeout.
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
            lock(&self.pool.breaker).failure(now, &self.pool.cfg, false);
            return;
        }
        lock(&self.pool.breaker).success(&self.pool.cfg);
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
        assert_eq!(p.acquire(Priority::Blocking).await.err(), Some(PoolError::Open), "no dialing while open");
        p.dialer.fail.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(80)).await;
        // Half-open: the probe goes through, and a concurrent request is still refused.
        *p.dialer.delay.lock().unwrap() = Duration::from_millis(40);
        let probe = tokio::spawn({
            let p = Arc::clone(&p);
            async move { p.acquire(Priority::Blocking).await.map(drop) }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(p.acquire(Priority::Blocking).await.err(), Some(PoolError::Open));
        probe.await.unwrap().unwrap();
        assert!(!p.is_open(), "a good probe closes the breaker");
    }

    #[tokio::test]
    async fn a_refused_login_opens_the_breaker_at_once() {
        let s = MockServer::new();
        s.require_auth("u", "right");
        let mut d = MockDialer::new(&s);
        d.auth = Some(("u".into(), "wrong".into()));
        let p = Pool::new(d, quick(4));
        assert_eq!(p.acquire(Priority::Blocking).await.err(), Some(PoolError::Dial(ClientError::Auth)));
        assert_eq!(p.acquire(Priority::Blocking).await.err(), Some(PoolError::Open));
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
