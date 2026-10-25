//! The proxy service: cache lookup, single-flight upstream calls, stale-if-error, the circuit
//! breaker and download links (spec §5, §7, §8.2). The HTTP layer lives in `http::routes::torznab`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::OnceCell;

use super::params::{Kind, Mode as QueryMode, Query};
use super::stats;
use super::upstream::{self, CAPS_CAP, FetchError, PAGE_CAP, Target};
use super::xml::{self, Caps, Page, ParseError};
use crate::arr::{HttpClient, validate_base_url};
use crate::db::indexers::{self as db, CachePut, IndexerRow};
use crate::hex;
use crate::secrets::{SecretKey, SecretString};

pub const MAX_CACHE_BYTES: i64 = 1024 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 5 * 1024 * 1024;
const LINK_TTL_SECS: i64 = 24 * 3600;
const JANITOR_SECS: u64 = 300;
/// Most releases in an answer merged from several searches (the parser's page limit).
const MAX_MERGED: usize = 500;

/// Bumped whenever cached answers are removed on purpose (a hunt purge, a user purge, a changed
/// connection), so the in-memory copies below stop being served at once.
static CACHE_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Forget every in-memory copy of a cached answer. Called by the code that deletes cache rows.
pub fn cache_changed() {
    CACHE_EPOCH.fetch_add(1, Ordering::Relaxed);
}

/// Most decoded answers kept in memory, and their estimated total size (spec language-titles §7.4:
/// a hit must not cost a database read and a JSON decode, and an expanded search makes several).
const L1_MAX_ENTRIES: usize = 512;
const L1_MAX_BYTES: usize = 64 * 1024 * 1024;

struct L1Entry {
    stored: Arc<Stored>,
    fresh_until: i64,
    epoch: u64,
    at: Instant,
    bytes: usize,
}

#[derive(Default)]
struct L1 {
    map: HashMap<[u8; 32], L1Entry>,
    bytes: usize,
}

fn estimate(s: &Stored) -> usize {
    match s {
        Stored::Caps(_) => 4096,
        Stored::Page(p) => 600 + p.releases.len() * 1000,
    }
}
/// What is kept in the cache. Release links are encrypted (`link` holds hex of the ciphertext).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", content = "v")]
enum Stored {
    Caps(Caps),
    Page(Page),
}

/// Where an answer came from (`X-Predatarr-Cache`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Hit,
    Miss,
    /// The upstream failed; an older answer was served.
    Stale,
    /// Another request for the same thing was already in flight.
    Coalesced,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Stale => "stale",
            Self::Coalesced => "coalesced",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyError {
    /// The indexer is off, or predatarr's credentials for it were refused (fix the key, then test it).
    Disabled,
    /// No upstream call is made until `retry_after` seconds have passed.
    Backoff {
        retry_after: u64,
        rate_limited: bool,
    },
    Fetch(FetchError),
    /// The upstream's capabilities do not offer this search function.
    NotSupported,
    Internal,
}

impl From<sqlx::Error> for ProxyError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "indexer proxy storage failed");
        Self::Internal
    }
}

type Flight = Arc<OnceCell<Result<Arc<Stored>, ProxyError>>>;

pub struct Indexers {
    pub(crate) db: SqlitePool,
    pub(crate) key: Arc<SecretKey>,
    pub(crate) http: HttpClient,
    flights: Mutex<HashMap<[u8; 32], Flight>>,
    /// Instances with a sync running or queued (one at a time per instance).
    pub(crate) syncing: Mutex<std::collections::HashSet<i64>>,
    pub(crate) sync_locks: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>,
    /// Per-indexer pacing and concurrency (spec §8.1).
    limiters: Mutex<HashMap<i64, Arc<Limiter>>>,
    /// Clients that go through an indexer's outbound proxy, rebuilt when the proxy changes.
    proxied: Mutex<HashMap<i64, (Vec<u8>, HttpClient)>>,
    /// Hits and usage counted since the last flush: written in batches, never per request.
    pending: Mutex<Pending>,
    /// When each instance's proxy key was last marked as used (it is written at most once a minute).
    key_touched: Mutex<HashMap<i64, i64>>,
    /// What a `/torznab` request needs to know to be let in, kept a few seconds (spec §13: a hit
    /// must stay cheap). Any change made through predatarr clears it.
    auth: Mutex<AuthCache>,
    /// Decoded fresh answers, so a hit costs no database read.
    l1: std::sync::RwLock<L1>,
}

type AuthCache = HashMap<(i64, i64), (Instant, Arc<AuthEntry>)>;

/// The proxy key of an instance and the indexer row and link it asks for.
pub struct AuthEntry {
    pub key: zeroize::Zeroizing<Vec<u8>>,
    pub pair: Option<(IndexerRow, db::LinkRow)>,
}

const AUTH_TTL: Duration = Duration::from_secs(5);
const AUTH_MAX: usize = 1024;

#[derive(Default)]
struct Pending {
    hits: HashMap<[u8; 32], (i64, i64)>,
    /// (indexer, unix hour, column): written to the hour's day and, for cache counters, the hour.
    usage: HashMap<(i64, i64, &'static str), i64>,
    calls: HashMap<db::CallKey, db::CallAdd>,
    answers: HashMap<db::AnswerKey, db::AnswerAdd>,
}

/// Hourly answer statistics are kept this long; the page reaches back 30 days.
const ANSWER_KEEP_HOURS: i64 = 32 * 24;

/// One answer predatarr gave the *arr (spec §8.4), for `record_answer`.
#[derive(Debug, Clone, Copy)]
pub struct Answered {
    pub instance_id: i64,
    pub indexer_id: i64,
    pub kind: Kind,
    /// `None` for an error answer.
    pub origin: Option<Origin>,
    pub elapsed: Duration,
    pub releases: usize,
    pub filtered: usize,
    pub extras: usize,
}

/// Spaces an indexer's upstream calls and caps how many run at once.
struct Limiter {
    next: tokio::sync::Mutex<Option<Instant>>,
    permits: Arc<Semaphore>,
    size: i64,
}

/// The longest a request waits for its turn before the *arr is told to back off instead.
const MAX_WAIT: Duration = Duration::from_secs(5);

struct Job {
    ix: IndexerRow,
    query: Query,
    kind: Kind,
}

/// (fresh, stale-if-error) seconds, spec §7.2.
fn ttl(kind: Kind, empty: bool) -> (i64, i64) {
    match (kind, empty) {
        (Kind::Caps, _) => (24 * 3600, 7 * 86_400),
        (Kind::Rss, _) => (300, 6 * 3600),
        (Kind::Search, true) => (600, 3600),
        (Kind::Search, false) => (3600, 24 * 3600),
    }
}

fn map_parse(e: ParseError) -> FetchError {
    match e {
        ParseError::Api { code } => FetchError::from_api_code(code),
        ParseError::Invalid => FetchError::Invalid,
    }
}

impl Indexers {
    pub fn new(db: SqlitePool, key: Arc<SecretKey>, http: HttpClient) -> Arc<Self> {
        Arc::new(Self {
            db,
            key,
            http,
            flights: Mutex::new(HashMap::new()),
            syncing: Mutex::new(Default::default()),
            sync_locks: Mutex::new(HashMap::new()),
            limiters: Mutex::new(HashMap::new()),
            proxied: Mutex::new(HashMap::new()),
            pending: Mutex::new(Pending::default()),
            key_touched: Mutex::new(HashMap::new()),
            auth: Mutex::new(HashMap::new()),
            l1: std::sync::RwLock::default(),
        })
    }

    fn l1_get(&self, key: &[u8; 32], now: i64) -> Option<Arc<Stored>> {
        let l1 = self.l1.read().unwrap_or_else(|e| e.into_inner());
        let e = l1.map.get(key)?;
        (now < e.fresh_until && e.epoch == CACHE_EPOCH.load(Ordering::Relaxed)).then(|| e.stored.clone())
    }

    /// Keep a fresh answer in memory. `epoch` is the value read before the answer was looked up, so
    /// a purge that ran in between wins.
    fn l1_put(&self, key: [u8; 32], stored: Arc<Stored>, fresh_until: i64, epoch: u64) {
        let bytes = estimate(&stored);
        if bytes > L1_MAX_BYTES / 8 {
            return;
        }
        let mut l1 = self.l1.write().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = l1.map.insert(key, L1Entry { stored, fresh_until, epoch, at: Instant::now(), bytes }) {
            l1.bytes -= old.bytes;
        }
        l1.bytes += bytes;
        if l1.map.len() > L1_MAX_ENTRIES || l1.bytes > L1_MAX_BYTES {
            // drop the oldest quarter
            let mut order: Vec<([u8; 32], Instant)> = l1.map.iter().map(|(k, e)| (*k, e.at)).collect();
            order.sort_by_key(|(_, at)| *at);
            for (k, _) in order.into_iter().take(l1.map.len() / 4 + 1) {
                if let Some(e) = l1.map.remove(&k) {
                    l1.bytes -= e.bytes;
                }
            }
        }
    }

    /// Trim the cache now and then (expired first, then least recently hit).
    pub fn start_janitor(self: &Arc<Self>) {
        let flusher = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(2));
            loop {
                tick.tick().await;
                flusher.flush().await;
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(JANITOR_SECS));
            loop {
                tick.tick().await;
                let now = crate::now();
                if let Err(e) = db::cache_trim(&me.db, MAX_CACHE_BYTES, now).await {
                    tracing::warn!(error = %e, "trimming the indexer cache failed");
                }
                let _ = db::file_trim(&me.db, now).await;
                let _ = db::usage_trim(&me.db, db::day_of(now) - 365).await;
                let _ = db::calls_trim(&me.db, db::day_of(now) - 365).await;
                let _ = db::hourly_trim(&me.db, db::hour_of(now) - db::HOURLY_KEEP).await;
                let _ = db::answers_trim(&me.db, db::hour_of(now) - ANSWER_KEEP_HOURS).await;
            }
        });
    }

    // ---- targets -------------------------------------------------------------------------------

    pub fn target(&self, ix: &IndexerRow) -> Option<Target> {
        let base = validate_base_url(&ix.base_url, ix.allow_http).ok()?;
        let plain = self.key.decrypt(&ix.api_key_enc, &db::api_key_aad(ix.id)).ok()?;
        let key = SecretString::from(String::from_utf8(plain.to_vec()).ok()?);
        Some(Target {
            client: self.client_for(ix)?,
            base,
            api_path: ix.api_path.clone(),
            key,
            timeout: Duration::from_secs(ix.timeout_s.clamp(5, 25) as u64),
        })
    }

    /// The client for an indexer: the shared one, or one through its outbound proxy.
    pub fn client_for(&self, ix: &IndexerRow) -> Option<HttpClient> {
        let Some(enc) = &ix.proxy_url_enc else { return Some(self.http.clone()) };
        let mut clients = self.proxied.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((stored, client)) = clients.get(&ix.id)
            && stored == enc
        {
            return Some(client.clone());
        }
        let url = self.key.decrypt(enc, &db::outbound_proxy_aad(ix.id)).ok()?;
        let client = HttpClient::with_proxy(None, std::str::from_utf8(&url).ok()?).ok()?;
        clients.insert(ix.id, (enc.clone(), client.clone()));
        Some(client)
    }

    /// A client through `proxy_url` (to test a proxy before it is saved), or the shared one.
    pub fn client_via(&self, proxy_url: Option<&str>) -> Option<HttpClient> {
        match proxy_url {
            Some(u) => HttpClient::with_proxy(None, u).ok(),
            None => Some(self.http.clone()),
        }
    }

    /// Ask an indexer for its capabilities now, bypassing the cache (the GUI's Test button).
    pub async fn probe_caps(&self, target: &Target) -> Result<Caps, FetchError> {
        let body = upstream::get_xml(target, &[("t", "caps".to_owned())], CAPS_CAP).await?;
        xml::parse_caps(&body).map_err(map_parse)
    }

    /// The GUI's Test button: caps, then one RSS-style search like the *arr's own test (spec
    /// §12.2). Many indexers answer `t=caps` without looking at the key, so only the search proves it.
    pub async fn probe(&self, target: &Target) -> Result<Caps, FetchError> {
        let caps = self.probe_caps(target).await?;
        let t = [("search", "search"), ("tv-search", "tvsearch"), ("movie-search", "movie")]
            .into_iter()
            .find(|(mode, _)| caps.supports(mode))
            .map_or("search", |(_, t)| t);
        let pairs =
            [("t", t.to_owned()), ("extended", "1".to_owned()), ("offset", "0".to_owned()), ("limit", "1".to_owned())];
        let body = upstream::get_xml(target, &pairs, PAGE_CAP).await?;
        xml::parse_page(&body).map_err(map_parse)?;
        Ok(caps)
    }

    // ---- public lookups --------------------------------------------------------------------------

    pub async fn caps(self: &Arc<Self>, ix: &IndexerRow) -> Result<(Caps, Origin), ProxyError> {
        let query = caps_query();
        let (stored, origin) = self.cached(ix, query, Kind::Caps).await?;
        match &*stored {
            Stored::Caps(c) => Ok((c.clone(), origin)),
            Stored::Page(_) => Err(ProxyError::Internal),
        }
    }

    pub async fn search(self: &Arc<Self>, ix: &IndexerRow, query: &Query) -> Result<(Page, Origin), ProxyError> {
        if let Some(caps) = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<Caps>(j).ok()) {
            let wanted = match query.mode {
                QueryMode::Movie => "movie-search",
                QueryMode::TvSearch => "tv-search",
                _ => "search",
            };
            if !caps.supports(wanted) {
                return Err(ProxyError::NotSupported);
            }
        }
        let (stored, origin) = self.cached(ix, query.clone(), query.kind()).await?;
        match &*stored {
            Stored::Page(p) => Ok((p.clone(), origin)),
            Stored::Caps(_) => Err(ProxyError::Internal),
        }
    }

    /// Whether the indexer can take extra text searches now: not backing off, and at least a fifth
    /// of its daily query limit left, so expansion never starves the *arr's own searches and RSS
    /// (docs/specs/language-titles.md §7.2).
    async fn has_room_for_extras(&self, ix: &IndexerRow) -> bool {
        let now = crate::now();
        if ix.state != "ok" || ix.backoff_until.is_some_and(|u| u > now) {
            return false;
        }
        let Some(limit) = ix.queries_per_day.filter(|l| *l > 0) else {
            return true;
        };
        match db::usage_day(&self.db, ix.id, db::day_of(now)).await {
            Ok(u) => (limit - u.queries) * 5 >= limit,
            Err(_) => false,
        }
    }

    /// The *arr's search plus `extras` (text searches for the same item), all through the cache
    /// and the budgets. The first search decides success: a failing extra is ignored, so an
    /// expansion never makes a search worse. Returns how many extras ran, and how many releases the
    /// first search brought by itself (whether its page was full).
    pub async fn search_with_extras(
        self: &Arc<Self>,
        ix: &IndexerRow,
        query: &Query,
        extras: Vec<Query>,
    ) -> Result<(Page, Origin, usize, usize), ProxyError> {
        if extras.is_empty() || query.offset > 0 || !self.has_room_for_extras(ix).await {
            let (page, origin) = self.search(ix, query).await?;
            let base = page.releases.len();
            return Ok((page, origin, 0, base));
        }
        let ran = extras.len();
        let (base, rest) = tokio::join!(
            self.search(ix, query),
            futures_util::future::join_all(extras.iter().map(|q| self.search(ix, q)))
        );
        let (mut page, origin) = base?;
        let base_len = page.releases.len();
        let mut seen: std::collections::HashSet<String> = page.releases.iter().map(|r| r.guid.clone()).collect();
        let mut same: std::collections::HashSet<(String, u64)> =
            page.releases.iter().map(|r| (r.title.to_lowercase(), r.size)).collect();
        for result in rest {
            let Ok((extra, _)) = result else { continue };
            for r in extra.releases {
                if page.releases.len() >= MAX_MERGED {
                    break;
                }
                if seen.insert(r.guid.clone()) && same.insert((r.title.to_lowercase(), r.size)) {
                    page.releases.push(r);
                }
            }
        }
        page.total = page.total.max(page.releases.len() as u64);
        Ok((page, origin, ran, base_len))
    }

    // ---- the cache -------------------------------------------------------------------------------

    async fn cached(
        self: &Arc<Self>,
        ix: &IndexerRow,
        query: Query,
        kind: Kind,
    ) -> Result<(Arc<Stored>, Origin), ProxyError> {
        let key = query.cache_key(ix.id);
        let now = crate::now();
        if let Some(stored) = self.l1_get(&key, now) {
            self.note_hit(&key, now);
            self.count(ix.id, "cache_hits");
            return Ok((stored, Origin::Hit));
        }
        let epoch = CACHE_EPOCH.load(Ordering::Relaxed);
        let hit = db::cache_get(&self.db, &key, now).await?;
        let decoded = hit.as_ref().and_then(|r| serde_json::from_slice::<Stored>(&r.body).ok());
        if let (Some(row), Some(stored)) = (&hit, &decoded) {
            if now < row.fresh_until {
                self.note_hit(&key, now);
                self.count(ix.id, "cache_hits");
                let shared = Arc::new(stored.clone());
                self.l1_put(key, shared.clone(), row.fresh_until, epoch);
                return Ok((shared, Origin::Hit));
            }
            // RSS is polled on a timer: answer at once and refresh behind the scenes.
            if kind == Kind::Rss && now < row.fresh_until + (row.fresh_until - row.created_at) {
                let me = self.clone();
                let job = Job { ix: ix.clone(), query, kind };
                tokio::spawn(async move {
                    let _ = me.flight(key, &job).await;
                });
                self.note_hit(&key, now);
                self.count(ix.id, "cache_hits");
                return Ok((Arc::new(stored.clone()), Origin::Hit));
            }
        }
        let job = Job { ix: ix.clone(), query, kind };
        let (result, coalesced) = self.flight(key, &job).await;
        match result {
            Ok(stored) => Ok((stored, if coalesced { Origin::Coalesced } else { Origin::Miss })),
            // Each error costs the indexer minutes in the *arr: an older answer is better.
            Err(e) => match decoded {
                Some(stored) => {
                    self.count(ix.id, "stale_served");
                    Ok((Arc::new(stored), Origin::Stale))
                }
                None => Err(e),
            },
        }
    }

    /// One upstream call per key at a time; the others wait for its result.
    async fn flight(self: &Arc<Self>, key: [u8; 32], job: &Job) -> (Result<Arc<Stored>, ProxyError>, bool) {
        let cell: Flight = {
            let mut flights = self.flights.lock().unwrap_or_else(|e| e.into_inner());
            flights.entry(key).or_insert_with(|| Arc::new(OnceCell::new())).clone()
        };
        let mine = AtomicBool::new(false);
        let result = cell
            .get_or_init(|| async {
                mine.store(true, Ordering::Relaxed);
                let epoch = CACHE_EPOCH.load(Ordering::Relaxed);
                let stored = self.upstream_call(job).await?;
                match self.store(&key, job, &stored).await {
                    Ok(()) => {
                        let empty = matches!(&stored, Stored::Page(p) if p.releases.is_empty());
                        let shared = Arc::new(stored);
                        self.l1_put(key, shared.clone(), crate::now() + ttl(job.kind, empty).0, epoch);
                        Ok(shared)
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "storing an indexer answer in the cache failed");
                        Ok(Arc::new(stored))
                    }
                }
            })
            .await
            .clone();
        let mine = mine.load(Ordering::Relaxed);
        if mine {
            self.flights.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
        }
        (result, !mine)
    }

    async fn store(&self, key: &[u8; 32], job: &Job, stored: &Stored) -> Result<(), sqlx::Error> {
        let body = serde_json::to_vec(stored).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        if body.len() > MAX_ENTRY_BYTES {
            return Ok(());
        }
        let empty = matches!(stored, Stored::Page(p) if p.releases.is_empty());
        let now = crate::now();
        let (fresh, stale) = ttl(job.kind, empty);
        let terms = job.query.terms();
        db::cache_put(
            &self.db,
            &CachePut {
                key,
                indexer_id: job.ix.id,
                kind: job.kind.as_str(),
                body: &body,
                empty,
                fresh_until: now + fresh,
                stale_until: now + stale,
                terms: &terms,
            },
            now,
        )
        .await
    }

    // ---- upstream, with the breaker ----------------------------------------------------------------

    async fn upstream_call(&self, job: &Job) -> Result<Stored, ProxyError> {
        let ix = &job.ix;
        let now = crate::now();
        if !ix.enabled || ix.state == "disabled" {
            return Err(ProxyError::Disabled);
        }
        if let Some(until) = ix.backoff_until.filter(|u| *u > now) {
            return Err(ProxyError::Backoff {
                retry_after: (until - now) as u64,
                rate_limited: ix.last_error.as_deref() == Some("indexer_rate_limited"),
            });
        }
        let Some(target) = self.target(ix) else {
            tracing::error!(indexer = ix.id, "the stored indexer connection cannot be used");
            return Err(ProxyError::Internal);
        };
        // Wait for this indexer's turn, then spend one of the day's queries (spec §8.1).
        let _permit = self.admit(ix).await?;
        if !db::take_query(&self.db, ix.id, db::day_of(now), ix.queries_per_day).await? {
            return Err(ProxyError::Backoff { retry_after: db::secs_to_midnight(now), rate_limited: true });
        }
        let started = Instant::now();
        let fetched = self.fetch(&target, job).await;
        let elapsed = started.elapsed();
        match &fetched {
            Ok(Stored::Page(p)) => self.record_call(ix.id, job.kind.as_str(), "ok", elapsed, Some(p.releases.len())),
            Ok(Stored::Caps(_)) => self.record_call(ix.id, job.kind.as_str(), "ok", elapsed, None),
            Err(e) => self.record_call(ix.id, job.kind.as_str(), stats::outcome_of(e), elapsed, None),
        }
        match fetched {
            Ok(stored) => {
                if let Stored::Caps(c) = &stored
                    && let Ok(json) = serde_json::to_string(c)
                {
                    db::put_caps(&self.db, ix.id, &json, now).await?;
                }
                db::record_ok(&self.db, ix.id, now).await?;
                self.invalidate_auth();
                Ok(stored)
            }
            Err(e) => {
                self.count(ix.id, "errors");
                self.record_failure(ix, &e, now).await?;
                self.invalidate_auth();
                Err(ProxyError::Fetch(e))
            }
        }
    }

    /// Count a cache hit of `key` (and a usage counter) in memory; `flush` writes it out.
    pub(crate) fn note_hit(&self, key: &[u8; 32], now: i64) {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let e = p.hits.entry(*key).or_insert((0, now));
        e.0 += 1;
        e.1 = now;
    }

    /// Add to a usage counter without making the request wait for a write.
    pub(crate) fn count(&self, indexer_id: i64, column: &'static str) {
        let hour = db::hour_of(crate::now());
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()).usage.entry((indexer_id, hour, column)).or_insert(0) +=
            1;
    }

    /// Count one upstream call for the statistics (spec §8.3): its kind, how it ended, how long it
    /// took and, for searches, how many releases it brought. Written by `flush`.
    pub(crate) fn record_call(
        &self,
        indexer_id: i64,
        kind: &'static str,
        outcome: &'static str,
        elapsed: Duration,
        results: Option<usize>,
    ) {
        let ms = stats::millis(elapsed);
        let key = (indexer_id, db::hour_of(crate::now()), kind, outcome, stats::bucket_of(ms));
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let a = p.calls.entry(key).or_default();
        a.calls += 1;
        a.ms_sum = a.ms_sum.saturating_add(ms);
        a.ms_max = a.ms_max.max(ms);
        if let Some(n) = results {
            a.results += i64::try_from(n).unwrap_or(i64::MAX);
            a.empty += i64::from(n == 0);
        }
    }

    /// Count one answer to the *arr for the smart indexing statistics (spec §8.4): its kind, where
    /// it came from, how long predatarr took and what it carried. Written by `flush`.
    pub fn record_answer(&self, a: &Answered) {
        let ms = stats::millis(a.elapsed);
        let origin = a.origin.map_or("error", Origin::as_str);
        let hour = crate::now().div_euclid(3600);
        let key = (hour, a.instance_id, a.indexer_id, a.kind.as_str(), origin, stats::bucket_of(ms));
        let n = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let e = p.answers.entry(key).or_default();
        e.answers += 1;
        e.ms_sum = e.ms_sum.saturating_add(ms);
        e.ms_max = e.ms_max.max(ms);
        e.releases = e.releases.saturating_add(n(a.releases));
        e.filtered = e.filtered.saturating_add(n(a.filtered));
        e.extras = e.extras.saturating_add(n(a.extras));
    }

    /// Write the counted hits, usage, calls and answers. Called every couple of seconds, and before
    /// anything reads them back.
    pub async fn flush(&self) {
        let (hits, usage, calls, answers) = {
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            (
                std::mem::take(&mut p.hits),
                std::mem::take(&mut p.usage),
                std::mem::take(&mut p.calls),
                std::mem::take(&mut p.answers),
            )
        };
        if !answers.is_empty() {
            let rows: Vec<_> = answers.into_iter().collect();
            if let Err(e) = db::answers_add_many(&self.db, &rows).await {
                tracing::warn!(error = %e, "recording answer statistics failed");
            }
        }
        if !hits.is_empty() {
            let rows: Vec<_> = hits.into_iter().map(|(k, (n, t))| (k, n, t)).collect();
            if let Err(e) = db::cache_touch_many(&self.db, &rows).await {
                tracing::warn!(error = %e, "recording cache hits failed");
            }
        }
        if !usage.is_empty() {
            let rows: Vec<_> = usage.into_iter().map(|((i, d, c), n)| (i, d, c, n)).collect();
            if let Err(e) = db::bump_many(&self.db, &rows).await {
                tracing::warn!(error = %e, "recording indexer usage failed");
            }
        }
        if !calls.is_empty() {
            let rows: Vec<_> = calls.into_iter().collect();
            if let Err(e) = db::calls_add_many(&self.db, &rows).await {
                tracing::warn!(error = %e, "recording indexer call statistics failed");
            }
        }
    }

    /// The key of `instance_id` with the indexer and link it asks for, or `None` if it has no key.
    pub async fn proxy_auth(&self, instance_id: i64, indexer_id: i64) -> Result<Option<Arc<AuthEntry>>, sqlx::Error> {
        let slot = (instance_id, indexer_id);
        if let Some((at, entry)) = self.auth.lock().unwrap_or_else(|e| e.into_inner()).get(&slot)
            && at.elapsed() < AUTH_TTL
        {
            return Ok(Some(entry.clone()));
        }
        let Some(row) = db::get_proxy_key(&self.db, instance_id).await? else { return Ok(None) };
        let Ok(key) = self.key.decrypt(&row.key_enc, &db::proxy_key_aad(instance_id)) else { return Ok(None) };
        let pair = if instance_id < 1 || indexer_id < 1 {
            None
        } else {
            match (db::get(&self.db, indexer_id).await?, db::get_link(&self.db, indexer_id, instance_id).await?) {
                (Some(ix), Some(link)) => Some((ix, link)),
                _ => None,
            }
        };
        let entry = Arc::new(AuthEntry { key, pair });
        let mut map = self.auth.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= AUTH_MAX {
            map.clear();
        }
        map.insert(slot, (Instant::now(), entry.clone()));
        Ok(Some(entry))
    }

    /// Forget what `proxy_auth` remembered: something changed.
    pub fn invalidate_auth(&self) {
        self.auth.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Mark an instance's proxy key as used, at most once a minute.
    pub(crate) fn touch_proxy_key(self: &Arc<Self>, instance_id: i64, now: i64) {
        {
            let mut t = self.key_touched.lock().unwrap_or_else(|e| e.into_inner());
            if t.get(&instance_id).is_some_and(|last| now - last < 60) {
                return;
            }
            t.insert(instance_id, now);
        }
        let db = self.db.clone();
        tokio::spawn(async move {
            let _ = db::touch_proxy_key(&db, instance_id, now).await;
        });
    }

    /// The indexer's turn: at most `max_concurrent` calls at once, `min_interval_ms` apart.
    /// A request that would wait longer than a few seconds is turned away instead.
    pub(crate) async fn admit(&self, ix: &IndexerRow) -> Result<OwnedSemaphorePermit, ProxyError> {
        let limiter = {
            let mut limiters = self.limiters.lock().unwrap_or_else(|e| e.into_inner());
            let fresh = limiters.get(&ix.id).is_none_or(|l| l.size != ix.max_concurrent);
            if fresh {
                limiters.insert(
                    ix.id,
                    Arc::new(Limiter {
                        next: tokio::sync::Mutex::new(None),
                        permits: Arc::new(Semaphore::new(ix.max_concurrent.clamp(1, 10) as usize)),
                        size: ix.max_concurrent,
                    }),
                );
            }
            limiters[&ix.id].clone()
        };
        if ix.min_interval_ms > 0 {
            let at = {
                let mut next = limiter.next.lock().await;
                let now = Instant::now();
                let at = next.map_or(now, |t| t.max(now));
                if at - now > MAX_WAIT {
                    return Err(ProxyError::Backoff { retry_after: (at - now).as_secs() + 1, rate_limited: false });
                }
                *next = Some(at + Duration::from_millis(ix.min_interval_ms as u64));
                at
            };
            tokio::time::sleep_until(at).await;
        }
        match tokio::time::timeout(MAX_WAIT, limiter.permits.clone().acquire_owned()).await {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err(ProxyError::Backoff { retry_after: MAX_WAIT.as_secs(), rate_limited: false }),
        }
    }

    async fn record_failure(&self, ix: &IndexerRow, e: &FetchError, now: i64) -> Result<(), sqlx::Error> {
        let (state, until) = match e {
            FetchError::Auth => ("disabled", None),
            FetchError::RateLimited(after) => ("degraded", Some(now + after.unwrap_or(900).clamp(60, 86_400) as i64)),
            _ => {
                let n = (ix.failures + 1).clamp(1, 7) as u32;
                ("degraded", Some(now + (30i64 << n).min(3600)))
            }
        };
        // `error` names the HTTP status or Newznab error code; it never holds the URL (it carries the key).
        tracing::warn!(indexer = ix.id, error = %e, code = e.code(), "indexer request failed");
        db::record_failure(&self.db, ix.id, e.code(), state, until).await
    }

    async fn fetch(&self, target: &Target, job: &Job) -> Result<Stored, FetchError> {
        if job.kind == Kind::Caps {
            return self.probe_caps(target).await.map(Stored::Caps);
        }
        let body = upstream::get_xml(target, &job.query.upstream_pairs(), PAGE_CAP).await?;
        let mut page = xml::parse_page(&body).map_err(map_parse)?;
        let aad = cache_link_aad(job.ix.id);
        for r in &mut page.releases {
            r.link = hex::encode(self.key.encrypt(r.link.as_bytes(), &aad));
        }
        Ok(Stored::Page(page))
    }

    // ---- download links -----------------------------------------------------------------------------

    /// A proxy link for one cached release, bound to an instance and an indexer, valid for 24 h.
    pub fn mint_link(&self, instance_id: i64, indexer_id: i64, stored_link: &str) -> Option<String> {
        let blob = hex::decode(stored_link)?;
        let url = self.key.decrypt(&blob, &cache_link_aad(indexer_id)).ok()?;
        let payload = serde_json::to_vec(&LinkPayload {
            u: String::from_utf8(url.to_vec()).ok()?,
            e: crate::now() + LINK_TTL_SECS,
        })
        .ok()?;
        Some(hex::encode(self.key.encrypt(&payload, &dl_aad(instance_id, indexer_id))))
    }

    /// The upstream URL behind a token, if it is genuine, for this pair, and not expired.
    pub fn open_link(&self, instance_id: i64, indexer_id: i64, token: &str) -> Option<String> {
        if token.len() > 8192 {
            return None;
        }
        let blob = hex::decode(token)?;
        let plain = self.key.decrypt(&blob, &dl_aad(instance_id, indexer_id)).ok()?;
        let p: LinkPayload = serde_json::from_slice(&plain).ok()?;
        (p.e > crate::now()).then_some(p.u)
    }

    pub fn http(&self) -> &HttpClient {
        &self.http
    }
}

#[derive(Serialize, Deserialize)]
struct LinkPayload {
    u: String,
    e: i64,
}

fn cache_link_aad(indexer_id: i64) -> Vec<u8> {
    format!("cachelink:{indexer_id}").into_bytes()
}

fn dl_aad(instance_id: i64, indexer_id: i64) -> Vec<u8> {
    format!("dl:{instance_id}:{indexer_id}").into_bytes()
}

fn caps_query() -> Query {
    Query::parse(&[("t".to_owned(), "caps".to_owned())]).expect("a bare caps query is valid")
}
