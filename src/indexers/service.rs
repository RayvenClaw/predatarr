//! The proxy service: cache lookup, single-flight upstream calls, stale-if-error, the circuit
//! breaker and download links (spec §5, §7, §8.2). The HTTP layer lives in `http::routes::torznab`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::OnceCell;

use super::params::{Kind, Mode as QueryMode, Query};
use super::stats;
use super::upstream::{self, CAPS_CAP, Caller, FetchError, Identity, PAGE_CAP, Target};
use super::xml::{self, Caps, Page, ParseError};
use crate::arr::client::local_ip;
use crate::arr::{HttpClient, validate_base_url};
use crate::db::indexers::{self as db, ArrRequestAdd, CachePut, IndexerRow, Logged, RequestAdd};
use crate::hex;
use crate::secrets::{SecretKey, SecretString};
use crate::titles::film::Wanted;

pub const MAX_CACHE_BYTES: i64 = 1024 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 5 * 1024 * 1024;
/// How long a link given to an *arr works. A delay profile has the *arr hold a release and its link
/// for up to `MAX_DELAY_MINUTES` before it grabs, so a link must outlast the longest delay.
const LINK_TTL_SECS: i64 = 8 * 24 * 3600;
const _: () = assert!(LINK_TTL_SECS > crate::settings::MAX_DELAY_MINUTES as i64 * 60);
/// How long a link of a manual search works: it only has to outlast the page it is on.
const MANUAL_LINK_TTL_SECS: i64 = 24 * 3600;
const JANITOR_SECS: u64 = 300;
/// Most releases in an answer merged from several searches (the parser's page limit).
const MAX_MERGED: usize = 500;
/// Fewest queries in a day before a rate limit is read as the indexer's daily limit (spec §8.2).
const LEARN_MIN: i64 = 20;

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
/// An answer as the proxy keeps it, in memory and in the cache. Release links are encrypted (`link`
/// holds hex of the ciphertext); `Indexers::pack` is how it is stored.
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
    /// The request limit set here for the indexer (or learned for it) is spent; no upstream call is
    /// made until `retry_after` seconds have passed. Not the indexer's word: it was never asked.
    Spent {
        retry_after: u64,
    },
    Fetch(FetchError),
    /// The upstream's capabilities do not offer this search function.
    NotSupported,
    Internal,
}

impl ProxyError {
    /// Stable code for the request log, the API and the GUI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "indexer_disabled",
            Self::Backoff { rate_limited: true, .. } => "indexer_rate_limited",
            Self::Backoff { rate_limited: false, .. } => "indexer_backing_off",
            Self::Spent { .. } => "query_limit_reached",
            Self::Fetch(e) => e.code(),
            Self::NotSupported => "not_supported",
            Self::Internal => "internal_error",
        }
    }
}

impl From<sqlx::Error> for ProxyError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "indexer proxy storage failed");
        Self::Internal
    }
}

type Flight = Arc<OnceCell<Result<Arc<Stored>, ProxyError>>>;

/// Removes a flight's entry when dropped, unless a newer flight took the key meanwhile.
struct Landing<'a> {
    flights: &'a Mutex<HashMap<[u8; 32], Flight>>,
    key: [u8; 32],
    cell: &'a Flight,
}

impl Drop for Landing<'_> {
    fn drop(&mut self) {
        let mut flights = self.flights.lock().unwrap_or_else(|e| e.into_inner());
        if flights.get(&self.key).is_some_and(|c| Arc::ptr_eq(c, self.cell)) {
            flights.remove(&self.key);
        }
    }
}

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
    /// The shared client restricted to public addresses, for release links a public indexer
    /// points elsewhere (built on first use).
    public: std::sync::OnceLock<Option<HttpClient>>,
    /// Clients that go through an indexer's outbound proxy, rebuilt when the proxy changes.
    proxied: Mutex<HashMap<i64, (Vec<u8>, HttpClient)>>,
    /// Whether each indexer is on the local network, by the base URL that was looked up.
    on_lan: Mutex<HashMap<i64, (String, bool)>>,
    /// Hits and usage counted since the last flush: written in batches, never per request.
    pending: Mutex<Pending>,
    /// When each instance's proxy key was last marked as used (it is written at most once a minute).
    key_touched: Mutex<HashMap<i64, i64>>,
    /// When each healthy indexer last had its `last_ok_at` written (at most once a minute).
    ok_noted: Mutex<HashMap<i64, i64>>,
    /// The backoff each indexer's last failure set: until when, and whether it was a rate limit.
    /// Calls check it besides their indexer row, which was read before the call started: a search
    /// with several title variants or pages, and the searches beside it, kept asking an indexer
    /// that had just said "rate limited" (nearly half of such answers).
    backoffs: Mutex<HashMap<i64, (i64, bool)>>,
    /// Each indexer's run of short rate-limit refusals (spec §8.2).
    throttles: Mutex<HashMap<i64, Throttle>>,
    /// What a `/torznab` request needs to know to be let in, kept a few seconds (spec §13: a hit
    /// must stay cheap). Any change made through predatarr clears it.
    auth: Mutex<AuthCache>,
    /// Decoded fresh answers, so a hit costs no database read.
    l1: std::sync::RwLock<L1>,
    /// When each RSS feed's poll was last queued for `rss_feed` (written at most every few minutes).
    feed_noted: Mutex<HashMap<[u8; 32], i64>>,
    /// When the prefetch last tried each feed, so a failing one is not retried every tick.
    prefetch_tried: Mutex<HashMap<[u8; 32], i64>>,
    /// The cache's maximum age in seconds (`cache_settings`), 0 = none. The janitor reloads it.
    max_age: AtomicI64,
    /// What each indexer's last answer said about its rate limit (headers), kept in memory.
    rated: Mutex<HashMap<i64, Rated>>,
    /// Completeness verdicts of Usenet releases the *arr fetched (spec §5.8).
    pub verdicts: super::complete::Verdicts,
    /// The audio languages found in Usenet releases the *arr fetched (spec §5.8.1).
    pub heard_audio: super::audio::Memory,
    /// Whether a release grabbed for a film is another one (spec §5.7.1).
    pub other_films: crate::titles::film::Memory,
    /// When each client key made its recent requests, for its per-minute limit (spec §5.11).
    client_hits: Mutex<HashMap<i64, std::collections::VecDeque<std::time::Instant>>>,
}

type AuthCache = HashMap<(i64, i64), (Instant, Arc<AuthEntry>)>;

/// The proxy key of an instance and the indexer row and link it asks for.
pub struct AuthEntry {
    pub key: zeroize::Zeroizing<Vec<u8>>,
    pub pair: Option<(IndexerRow, db::LinkRow)>,
    /// For a combined entry: every enabled link of its protocol with its enabled indexer.
    pub pairs: Vec<(IndexerRow, db::LinkRow)>,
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
    /// The request log (spec §8.5) and what each *arr request got (§8.6), oldest first.
    requests: Vec<Logged>,
    /// Requests dropped because the log could not be written fast enough.
    requests_dropped: u64,
    /// Releases the waiting *arr requests hold together.
    arr_releases: usize,
    /// RSS feeds the *arr polled: key → (indexer, canonical query, when).
    feeds: HashMap<[u8; 32], (i64, String, i64)>,
}

/// Most logged requests waiting for `flush`; more are dropped (and counted) rather than held.
const REQUESTS_PENDING_MAX: usize = 20_000;
/// Releases of *arr requests waiting for `flush`; a request that would pass it is dropped (counted
/// with the log's) rather than held.
const ARR_RELEASES_PENDING_MAX: usize = 200_000;

/// A feed counts as polled for this long after the *arr last asked for it: Radarr and Sonarr poll
/// RSS at most every 2 hours (spec §7.6).
pub const FEED_ACTIVE_SECS: i64 = 3 * 3600;
/// Feeds nobody polled for this long are forgotten.
const FEED_KEEP_SECS: i64 = 7 * 86_400;
/// A poll is written to `rss_feed` at most this often per feed.
const FEED_NOTE_SECS: i64 = 300;
/// Most feeds prefetched per indexer (the most recently polled ones).
const FEEDS_PER_INDEXER: i64 = 16;
/// A prefetched RSS answer stays fresh this much longer than the prefetch interval, so the *arr's
/// poll finds a fresh copy even when a prefetch runs late.
const PREFETCH_GRACE: i64 = 120;
/// A feed is fetched again this long before its prefetch interval is over.
const PREFETCH_LEAD: i64 = 30;
/// A feed whose prefetch failed is not tried again for this long.
const PREFETCH_RETRY: i64 = 60;
const PREFETCH_TICK: Duration = Duration::from_secs(20);
/// Prefetch intervals the API accepts, in minutes. Radarr and Sonarr poll every 10–120 minutes.
pub const PREFETCH_MINUTES: std::ops::RangeInclusive<i64> = 5..=120;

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

/// A rate-limit refusal that asks for a shorter wait than this is a burst limit (too many calls in
/// a short time), not a spent quota (spec §8.2).
const BURST_BELOW_SECS: u64 = 3_600;
/// A short refusal this soon after the last one's wait ended belongs to the same run.
const THROTTLE_RUN_SECS: i64 = 600;
/// How long calls stay spaced out after the last short refusal.
const PACE_KEEP_SECS: i64 = 3_600;
/// The longest they stay spaced out, for an indexer that refuses again whenever the spacing ends.
const PACE_KEEP_MAX_SECS: i64 = 86_400;

/// A run of short rate-limit refusals from one indexer: how many, when the last one came, when
/// its wait ends and how long the calls stay spaced out after it.
#[derive(Clone, Copy)]
struct Throttle {
    strikes: u32,
    at: i64,
    until: i64,
    keep: i64,
}

impl Throttle {
    /// The least a refusal of this run waits, whatever the indexer advertised: nothing extra for
    /// the first, then one minute doubling up to fifteen. An indexer whose quota is spent often
    /// advertises a few seconds for hours on end.
    fn floor_secs(strikes: u32) -> u64 {
        match strikes {
            0 | 1 => 1,
            n => (60u64 << (n - 2).min(4)).min(900),
        }
    }

    /// How far apart the indexer's calls are kept after this many refusals.
    fn pace(strikes: u32) -> Duration {
        Duration::from_millis(if strikes <= 1 { 500 } else { 1_000 })
    }
}

struct Job {
    ix: IndexerRow,
    query: Query,
    kind: Kind,
}

/// (fresh, stale-if-error) seconds, spec §7.2. An indexer whose RSS predatarr prefetches keeps it
/// fresh until the next prefetch is due (§7.6).
/// An indexer with its own cache age keeps search and RSS answers for exactly that long, fresh and
/// stale alike: an older answer is never served, not even when the indexer fails.
fn ttl(ix: &IndexerRow, kind: Kind, empty: bool) -> (i64, i64) {
    if kind != Kind::Caps
        && let Some(minutes) = ix.cache_max_age_minutes
    {
        let secs = minutes.clamp(1, 43_200) * 60;
        return (secs, secs);
    }
    match (kind, empty) {
        (Kind::Caps, _) => (24 * 3600, 7 * 86_400),
        (Kind::Rss, _) => match prefetch_secs(ix) {
            Some(secs) => (secs + PREFETCH_GRACE, (6 * 3600).max(2 * secs)),
            None => (300, 6 * 3600),
        },
        (Kind::Search, true) => (600, 3600),
        (Kind::Search, false) => (3600, 24 * 3600),
    }
}

/// The indexer's RSS prefetch interval in seconds, if it is on.
fn prefetch_secs(ix: &IndexerRow) -> Option<i64> {
    ix.rss_prefetch_minutes.filter(|m| PREFETCH_MINUTES.contains(m)).map(|m| m * 60)
}

/// Whether `url`'s host is on this host or the local network: an IP literal there, or a name all of
/// whose addresses are. One public address is enough to count as public, the stricter side: the
/// owner of a public name decides what else it resolves to. `None` for a name that doesn't resolve.
async fn on_local_network(url: &Url) -> Option<bool> {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => Some(local_ip(ip.into())),
        Some(url::Host::Ipv6(ip)) => Some(local_ip(ip.into())),
        Some(url::Host::Domain(name)) => {
            let port = url.port_or_known_default().unwrap_or(443);
            let addrs: Vec<_> = tokio::net::lookup_host((name, port)).await.ok()?.collect();
            (!addrs.is_empty()).then(|| addrs.iter().all(|a| local_ip(a.ip())))
        }
        None => None,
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
            public: std::sync::OnceLock::new(),
            proxied: Mutex::new(HashMap::new()),
            on_lan: Mutex::new(HashMap::new()),
            pending: Mutex::new(Pending::default()),
            key_touched: Mutex::new(HashMap::new()),
            ok_noted: Mutex::new(HashMap::new()),
            backoffs: Mutex::new(HashMap::new()),
            throttles: Mutex::new(HashMap::new()),
            auth: Mutex::new(HashMap::new()),
            l1: std::sync::RwLock::default(),
            feed_noted: Mutex::new(HashMap::new()),
            prefetch_tried: Mutex::new(HashMap::new()),
            max_age: AtomicI64::new(0),
            rated: Mutex::new(HashMap::new()),
            verdicts: Default::default(),
            heard_audio: Default::default(),
            other_films: Default::default(),
            client_hits: Mutex::new(HashMap::new()),
        })
    }

    /// Use a new maximum cache age (seconds) for the answers stored from now on.
    pub fn set_max_age(&self, max_age: Option<i64>) {
        self.max_age.store(max_age.unwrap_or(0), Ordering::Relaxed);
    }

    /// `ttl`, cut to the maximum cache age.
    fn ttl(&self, ix: &IndexerRow, kind: Kind, empty: bool) -> (i64, i64) {
        let (fresh, stale) = ttl(ix, kind, empty);
        match self.max_age.load(Ordering::Relaxed) {
            0 => (fresh, stale),
            max => (fresh.min(max), stale.min(max)),
        }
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
                match db::cache_max_age(&me.db).await {
                    Ok(age) => me.set_max_age(age),
                    Err(e) => tracing::warn!(error = %e, "reading the cache's maximum age failed"),
                }
                if let Err(e) = db::cache_trim(&me.db, MAX_CACHE_BYTES, now).await {
                    tracing::warn!(error = %e, "trimming the indexer cache failed");
                }
                let _ = db::file_trim(&me.db, now).await;
                let _ = db::hourly_trim(&me.db, db::hour_of(now) - db::HOURLY_KEEP).await;
                let _ = db::answers_trim(&me.db, db::hour_of(now) - ANSWER_KEEP_HOURS).await;
                let _ = db::feeds_trim(&me.db, now - FEED_KEEP_SECS).await;
            }
        });
        // Which indexer served a hunt's grab (SPEC §7.10), and who else offered what the *arr
        // downloaded (spec §8.3.1), once its answer is written.
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // The first pass names the grabs from before this was done, too.
            let mut since = 0;
            let mut looked = crate::db::grab_offers::Looked::default();
            loop {
                tick.tick().await;
                match crate::db::grab_offers::attribute(&me.db, since).await {
                    Ok(_) => since = crate::now() - crate::db::grab_offers::ATTRIBUTE_SECS,
                    Err(e) => tracing::warn!(error = %e, "naming the indexer of the hunts' grabs failed"),
                }
                if let Err(e) = crate::db::grab_offers::settle(&me.db, crate::now(), &mut looked).await {
                    tracing::warn!(error = %e, "looking up who else offered a download failed");
                }
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(PREFETCH_TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                me.prefetch_tick(crate::now()).await;
            }
        });
    }

    // ---- targets -------------------------------------------------------------------------------

    pub fn target(&self, ix: &IndexerRow) -> Option<Target> {
        let base = validate_base_url(&ix.base_url, ix.allow_http).ok()?;
        let plain = self.key.decrypt(&ix.api_key_enc, &db::api_key_aad(ix.id)).ok()?;
        let key = SecretString::from(String::from_utf8(plain.to_vec()).ok()?);
        Some(Target {
            client: Caller { http: self.client_for(ix)?, identity: Identity::of(ix) },
            base,
            api_path: ix.api_path.clone(),
            key,
            timeout: Duration::from_secs(ix.timeout_s.clamp(5, 25) as u64),
        })
    }

    /// The client for an indexer: the shared one, or one through its outbound proxy. `None` when
    /// that proxy cannot be used: the indexer waits, it never goes out directly instead.
    pub fn client_for(&self, ix: &IndexerRow) -> Option<HttpClient> {
        if ix.legacy_proxy_url_enc.is_some() {
            return None;
        }
        let Some(proxy_id) = ix.proxy_id else { return Some(self.http.clone()) };
        let enc = ix.proxy_url_enc.as_ref()?;
        let mut clients = self.proxied.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((stored, client)) = clients.get(&ix.id)
            && stored == enc
        {
            return Some(client.clone());
        }
        let endpoint = crate::proxy::open(&self.key, proxy_id, enc)?;
        let client = self.http.through(endpoint.url()).ok()?;
        clients.insert(ix.id, (enc.clone(), client.clone()));
        Some(client)
    }

    /// Whether the indexer is on the local network. Asked once per base URL: the DNS of a public
    /// indexer belongs to its owner, who could otherwise answer with a private address for just
    /// this question. A name that doesn't resolve counts as public and is asked again.
    async fn is_local(&self, ix: &IndexerRow, base: &Url) -> bool {
        {
            let known = self.on_lan.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((url, local)) = known.get(&ix.id)
                && *url == ix.base_url
            {
                return *local;
            }
        }
        let Some(local) = on_local_network(base).await else { return false };
        self.on_lan.lock().unwrap_or_else(|e| e.into_inner()).insert(ix.id, (ix.base_url.clone(), local));
        local
    }

    /// The client to fetch the release file at `link` with, and whether its addresses must be
    /// public. An indexer on this host or the local network is trusted with its links, like its
    /// base URL. A public one is not: its links must lead to a public address, its own host
    /// included, whose name it can point anywhere, or it could make predatarr call services on the
    /// local network. Through the indexer's proxy, the proxy resolves names; `upstream::download`
    /// still checks IP literals and names that can only be local.
    pub async fn download_client(&self, ix: &IndexerRow, link: &str) -> Option<(HttpClient, bool)> {
        Url::parse(link).ok()?;
        let base = Url::parse(&ix.base_url).ok()?;
        let proxied = ix.proxy_id.is_some() || ix.legacy_proxy_url_enc.is_some();
        // The proxy resolves a proxied indexer's name, so this host must not ask its own resolver:
        // that would show the name to the network the proxy hides it from. The proxy's view of the
        // name is unknown here, so it counts as public, the stricter side.
        let public_only = if proxied && matches!(base.host(), Some(url::Host::Domain(_))) {
            true
        } else {
            !self.is_local(ix, &base).await
        };
        // Any proxy, and a broken one too: `client_for` refuses that rather than going direct.
        if public_only && !proxied {
            let public = self.public.get_or_init(|| {
                self.http
                    .public_only()
                    .map_err(|e| tracing::warn!(error = %e, "building the public client failed"))
                    .ok()
            });
            return public.clone().map(|c| (c, true));
        }
        self.client_for(ix).map(|c| (c, public_only))
    }

    /// The client for an address someone typed in: it connects to public addresses only, and
    /// through `proxy_url` when one is given (the proxy then resolves the name).
    pub fn typed_address_client(&self, proxy_url: Option<&str>) -> Option<HttpClient> {
        match proxy_url {
            Some(u) => self.http.through(u).ok(),
            None => self
                .public
                .get_or_init(|| {
                    self.http
                        .public_only()
                        .map_err(|e| tracing::warn!(error = %e, "building the public client failed"))
                        .ok()
                })
                .clone(),
        }
    }

    /// A client through `proxy_url` (to test a proxy before it is saved), or the shared one.
    pub fn client_via(&self, proxy_url: Option<&str>) -> Option<HttpClient> {
        match proxy_url {
            Some(u) => self.http.through(u).ok(),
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
        self.search_in(ix, query, false).await
    }

    /// [`Self::search`] for a client key (spec §5.11): a cached answer as always, but no upstream
    /// call once less than a fifth of the indexer's own query limit is left, the share kept for
    /// Radarr's and Sonarr's searches and RSS (the same reserve as language-title expansion).
    pub async fn search_keeping_reserve(
        self: &Arc<Self>,
        ix: &IndexerRow,
        query: &Query,
    ) -> Result<(Page, Origin), ProxyError> {
        self.search_in(ix, query, true).await
    }

    async fn search_in(
        self: &Arc<Self>,
        ix: &IndexerRow,
        query: &Query,
        reserve: bool,
    ) -> Result<(Page, Origin), ProxyError> {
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
        let (stored, origin) = self.cached_in(ix, query.clone(), query.kind(), reserve).await?;
        match &*stored {
            Stored::Page(p) => Ok((p.clone(), origin)),
            Stored::Caps(_) => Err(ProxyError::Internal),
        }
    }

    /// The next `limit` of an indexer's cached search and RSS answers below `before` (rowid; start
    /// at `i64::MAX`), opened: each answer's terms (`Query::terms`) and its releases, links
    /// encrypted as [`Self::search`] gives them. The indexer is not asked and no hit is counted.
    /// Also returns where the next batch starts, `None` after the last. An answer that does not open
    /// is passed over.
    pub async fn cached_answers(
        self: &Arc<Self>,
        indexer_id: i64,
        before: i64,
        limit: i64,
    ) -> Result<(Vec<(String, Vec<xml::Release>)>, Option<i64>), sqlx::Error> {
        let rows = db::cache_scan(&self.db, indexer_id, crate::now(), before, limit).await?;
        let next = (usize::try_from(limit).is_ok_and(|l| rows.len() >= l)).then(|| rows.last().map(|r| r.rowid));
        let me = Arc::clone(self);
        // Decrypting and inflating a batch is CPU work: keep it off the async threads.
        let opened = tokio::task::spawn_blocking(move || {
            rows.into_iter()
                .filter_map(|r| {
                    let key: [u8; 32] = r.key.as_slice().try_into().ok()?;
                    match me.unpack(indexer_id, &key, &r.body)? {
                        Stored::Page(p) => Some((r.terms, p.releases)),
                        Stored::Caps(_) => None,
                    }
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        Ok((opened, next.flatten()))
    }

    /// Whether the indexer can take extra text searches now: not backing off, and at least a fifth
    /// of its daily query limit left, so expansion never starves the *arr's own searches and RSS
    /// (docs/specs/language-titles.md §7.2).
    async fn has_room_for_extras(&self, ix: &IndexerRow) -> bool {
        let now = crate::now();
        if ix.state != "ok" || ix.backoff_until.is_some_and(|u| u > now) {
            return false;
        }
        let (limit, unit) = ix.query_limit();
        let Some(limit) = limit.filter(|l| *l > 0) else {
            return true;
        };
        match db::used_in(&self.db, ix.id, now, "queries", unit).await {
            Ok(used) => (limit - used) * 5 >= limit,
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
        extras: Vec<crate::titles::plan::Extra>,
    ) -> Result<(Page, Origin, usize, usize), ProxyError> {
        if extras.is_empty() || query.offset > 0 || !self.has_room_for_extras(ix).await {
            let (page, origin) = self.search(ix, query).await?;
            let base = page.releases.len();
            return Ok((page, origin, 0, base));
        }
        let ran = extras.len();
        let (base, rest) = tokio::join!(
            self.search(ix, query),
            futures_util::future::join_all(extras.iter().map(|e| self.search(ix, &e.query)))
        );
        let (mut page, origin) = base?;
        let base_len = page.releases.len();
        let mut seen: std::collections::HashSet<String> = page.releases.iter().map(|r| r.guid.clone()).collect();
        let mut same: std::collections::HashSet<(String, u64)> =
            page.releases.iter().map(|r| (r.title.to_lowercase(), r.size)).collect();
        for (result, e) in rest.into_iter().zip(&extras) {
            let Ok((extra, _)) = result else { continue };
            for mut r in extra.releases {
                if page.releases.len() >= MAX_MERGED {
                    break;
                }
                if seen.insert(r.guid.clone()) && same.insert((r.title.to_lowercase(), r.size)) {
                    r.attrs.push((xml::VIA.to_owned(), e.source.clone()));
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
        self.cached_in(ix, query, kind, false).await
    }

    /// [`Self::cached`]; `reserve`: no upstream call into the share of the query limit kept for
    /// the *arr (an older copy is served instead, if there is one).
    async fn cached_in(
        self: &Arc<Self>,
        ix: &IndexerRow,
        query: Query,
        kind: Kind,
        reserve: bool,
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
        let decoded = hit.as_ref().and_then(|r| self.unpack(ix.id, &key, &r.body));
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
        if reserve && !self.has_room_for_extras(ix).await {
            if let Some(stored) = decoded {
                self.count(ix.id, "stale_served");
                return Ok((Arc::new(stored), Origin::Stale));
            }
            // No room for these: the indexer is not answering, or the limit's reserve is all that is left.
            if let Some(e) = self.backing_off(ix.id, now) {
                return Err(e);
            }
            let (_, unit) = ix.query_limit();
            return Err(ProxyError::Spent { retry_after: unit.retry_secs(now) });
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
                // Lands the flight however this call ends: done, or dropped because the *arr hung
                // up. Removed only after completion, a cancelled call with nobody waiting behind it
                // left its empty cell in `flights` for good.
                let _landing = Landing { flights: &self.flights, key, cell: &cell };
                let epoch = CACHE_EPOCH.load(Ordering::Relaxed);
                let stored = self.upstream_call(job).await?;
                match self.store(&key, job, &stored).await {
                    Ok(()) => {
                        let empty = matches!(&stored, Stored::Page(p) if p.releases.is_empty());
                        let shared = Arc::new(stored);
                        self.l1_put(key, shared.clone(), crate::now() + self.ttl(&job.ix, job.kind, empty).0, epoch);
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
        (result, !mine.load(Ordering::Relaxed))
    }

    /// Upstream calls in flight (their single-flight entries).
    #[doc(hidden)]
    pub fn flights_in_air(&self) -> usize {
        self.flights.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    async fn store(&self, key: &[u8; 32], job: &Job, stored: &Stored) -> Result<(), sqlx::Error> {
        let Some(body) = self.pack(job.ix.id, key, stored) else {
            return Ok(());
        };
        let empty = matches!(stored, Stored::Page(p) if p.releases.is_empty());
        let now = crate::now();
        let (fresh, stale) = self.ttl(&job.ix, job.kind, empty);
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
        // A refused key is tried again once its time comes (spec §8.2); until then it is off.
        if !ix.enabled || (ix.state == "disabled" && ix.backoff_until.is_some_and(|u| u > now)) {
            return Err(ProxyError::Disabled);
        }
        if let Some(until) = ix.backoff_until.filter(|u| *u > now) {
            return Err(ProxyError::Backoff {
                retry_after: (until - now) as u64,
                rate_limited: ix.last_error.as_deref() == Some("indexer_rate_limited"),
            });
        }
        if let Some(e) = self.backing_off(ix.id, now) {
            return Err(e);
        }
        let Some(target) = self.target(ix) else {
            tracing::error!(indexer = ix.id, "the stored indexer connection cannot be used");
            return Err(ProxyError::Internal);
        };
        // Wait for this indexer's turn, then spend one of the day's queries (spec §8.1).
        let _permit = self.admit(ix).await?;
        // The call that held the turn may have failed meanwhile.
        if let Some(e) = self.backing_off(ix.id, crate::now()) {
            return Err(e);
        }
        // A search stops a fifth short of the limit; RSS polls and caps use the rest.
        let (limit, unit) = if job.kind == Kind::Search { ix.search_limit() } else { ix.query_limit() };
        if !db::take_in(&self.db, ix.id, now, "queries", limit, unit).await? {
            return Err(ProxyError::Spent { retry_after: unit.retry_secs(now) });
        }
        let mut started = Instant::now();
        let mut fetched = self.fetch(&target, job).await;
        let mut elapsed = started.elapsed();
        // A burst limit that asks for a few seconds: wait them out and ask once more, in this call's
        // turn, so one refusal does not cost the search. Only for the first of a run (spec §8.2).
        if let Err(FetchError::RateLimited(Some(after))) = &fetched
            && Duration::from_secs(*after) <= MAX_WAIT
            && !self.in_throttle_run(ix.id, now)
        {
            let wait = self.strike(ix.id, *after, now);
            // The calls beside this one keep away from it meanwhile.
            self.backoffs.lock().unwrap_or_else(|e| e.into_inner()).insert(ix.id, (now + wait as i64, true));
            self.record_call(ix.id, job.kind.as_str(), stats::LIMITED, elapsed, None);
            self.count(ix.id, "errors");
            tracing::info!(
                indexer = ix.id,
                retry_after = *after,
                "the indexer asked for a short wait; asking once more"
            );
            tokio::time::sleep(Duration::from_secs(wait)).await;
            if !db::take_in(&self.db, ix.id, crate::now(), "queries", limit, unit).await? {
                return Err(ProxyError::Spent { retry_after: unit.retry_secs(now) });
            }
            started = Instant::now();
            fetched = self.fetch(&target, job).await;
            elapsed = started.elapsed();
        }
        let now = crate::now();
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
                    self.invalidate_auth();
                }
                self.record_ok(ix, now).await?;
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

    /// Log one request (spec §8.5). Written by `flush`; if the log falls far behind, the request is
    /// dropped rather than held in memory.
    pub fn log_request(&self, r: RequestAdd) {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if p.requests.len() >= REQUESTS_PENDING_MAX {
            p.requests_dropped += 1;
        } else {
            p.requests.push(Logged::Request(r));
        }
    }

    /// Log what one *arr request got (spec §8.6): its indexers' log rows and its releases. Written by
    /// `flush`, and dropped like a log row when the log falls far behind.
    pub fn log_arr_request(&self, r: ArrRequestAdd) {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let releases = r.releases.len().min(db::ARR_REQUEST_RELEASES_MAX);
        if p.requests.len() >= REQUESTS_PENDING_MAX || p.arr_releases + releases > ARR_RELEASES_PENDING_MAX {
            p.requests_dropped += 1 + r.legs.len() as u64;
        } else {
            p.arr_releases += releases;
            p.requests.push(Logged::Arr(r));
        }
    }

    /// Note that an *arr polled this RSS feed of `ix` (spec §7.6), so the prefetch knows to keep
    /// it fresh. Only first pages are prefetched; the *arr pages further only when they are full.
    pub fn note_feed(&self, ix: &IndexerRow, query: &Query) {
        if query.kind() != Kind::Rss || query.offset != 0 {
            return;
        }
        let key = query.cache_key(ix.id);
        let now = crate::now();
        {
            let mut noted = self.feed_noted.lock().unwrap_or_else(|e| e.into_inner());
            if noted.get(&key).is_some_and(|at| now - at < FEED_NOTE_SECS) {
                return;
            }
            if noted.len() >= 4096 {
                noted.clear();
            }
            noted.insert(key, now);
        }
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        p.feeds.insert(key, (ix.id, query.canonical(), now));
    }

    // ---- RSS prefetch (spec §7.6) -----------------------------------------------------------------

    /// Fetch the RSS feeds the *arr poll, for every indexer with prefetch on, whose cached answer
    /// is due (its interval is nearly over) or missing. Each fetch goes through the single-flight,
    /// the budgets and the breaker like any request, and only while the indexer has a fifth of its
    /// day's queries left. Returns how many feeds were fetched.
    pub async fn prefetch_tick(self: &Arc<Self>, now: i64) -> usize {
        self.prefetch_tried.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, at| now - *at < PREFETCH_RETRY);
        let indexers = match db::list(&self.db).await {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!(error = %e, "listing indexers for the RSS prefetch failed");
                return 0;
            }
        };
        let mut fetched = 0;
        for ix in indexers.into_iter().filter(|ix| ix.enabled && ix.state != "disabled") {
            let Some(interval) = prefetch_secs(&ix) else { continue };
            let feeds = match db::feeds_active(&self.db, ix.id, now - FEED_ACTIVE_SECS, FEEDS_PER_INDEXER).await {
                Ok(f) => f,
                Err(e) => {
                    tracing::warn!(indexer = ix.id, error = %e, "listing RSS feeds failed");
                    continue;
                }
            };
            for f in feeds {
                let Ok(key) = <[u8; 32]>::try_from(f.key.as_slice()) else { continue };
                if f.fetched_at.is_some_and(|at| at + interval - PREFETCH_LEAD > now) {
                    continue;
                }
                let Some(query) = Query::from_canonical(&f.query).filter(|q| q.kind() == Kind::Rss) else { continue };
                if query.cache_key(ix.id) != key {
                    continue;
                }
                if self.prefetch_tried.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&key) {
                    continue;
                }
                if !self.has_room_for_extras(&ix).await {
                    break;
                }
                self.prefetch_tried.lock().unwrap_or_else(|e| e.into_inner()).insert(key, now);
                if self.prefetch(&ix, key, query).await {
                    self.prefetch_tried.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                    fetched += 1;
                }
            }
        }
        fetched
    }

    /// Fetch one feed into the cache and log it as predatarr's own request.
    async fn prefetch(self: &Arc<Self>, ix: &IndexerRow, key: [u8; 32], query: Query) -> bool {
        let started = Instant::now();
        let canonical = query.canonical();
        let job = Job { ix: ix.clone(), query, kind: Kind::Rss };
        let (result, coalesced) = self.flight(key, &job).await;
        let (origin, error, releases) = match &result {
            Ok(stored) => {
                let n = match &**stored {
                    Stored::Page(p) => p.releases.len(),
                    Stored::Caps(_) => 0,
                };
                (if coalesced { "coalesced" } else { "miss" }, None, n)
            }
            Err(e) => {
                tracing::debug!(indexer = ix.id, error = e.code(), "an RSS prefetch failed");
                ("error", Some(e.code()), 0)
            }
        };
        self.log_request(RequestAdd {
            at: crate::now(),
            instance_id: None,
            indexer_id: ix.id,
            kind: Kind::Rss.as_str(),
            source: "prefetch",
            query: Some(canonical),
            title: None,
            origin,
            error,
            ms: stats::millis(started.elapsed()),
            releases: i64::try_from(releases).unwrap_or(i64::MAX),
            filtered: 0,
            extras: 0,
        });
        result.is_ok()
    }

    /// Write the counted hits, usage, calls and answers. Called every couple of seconds, and before
    /// anything reads them back.
    pub async fn flush(&self) {
        let (hits, usage, calls, answers, requests, dropped, feeds) = {
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            p.arr_releases = 0;
            (
                std::mem::take(&mut p.hits),
                std::mem::take(&mut p.usage),
                std::mem::take(&mut p.calls),
                std::mem::take(&mut p.answers),
                std::mem::take(&mut p.requests),
                std::mem::take(&mut p.requests_dropped),
                std::mem::take(&mut p.feeds),
            )
        };
        if dropped > 0 {
            tracing::warn!(dropped, "the indexer request log fell behind; some requests were not logged");
        }
        if !requests.is_empty()
            && let Err(e) = db::log_add_many(&self.db, &requests).await
        {
            tracing::warn!(error = %e, "writing the indexer request log failed");
        }
        if !feeds.is_empty() {
            let rows: Vec<_> = feeds.into_iter().map(|(k, (i, q, at))| (i, k, q, at)).collect();
            if let Err(e) = db::feeds_note_many(&self.db, &rows).await {
                tracing::warn!(error = %e, "recording polled RSS feeds failed");
            }
        }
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
        let entry = Arc::new(AuthEntry { key, pair, pairs: Vec::new() });
        // Only real indexer ids are remembered: the slots below 1 belong to the combined entries.
        if indexer_id < 1 {
            return Ok(Some(entry));
        }
        let mut map = self.auth.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= AUTH_MAX {
            map.clear();
        }
        map.insert(slot, (Instant::now(), entry.clone()));
        Ok(Some(entry))
    }

    /// `proxy_auth` for an instance's combined entry of one protocol (spec §5.6): the key, and the
    /// enabled links of enabled indexers it stands for, in indexer order.
    pub async fn proxy_auth_combined(
        &self,
        instance_id: i64,
        torrent: bool,
    ) -> Result<Option<Arc<AuthEntry>>, sqlx::Error> {
        // `proxy_auth` remembers positive indexer ids only, so these slots are the combined entries'.
        let slot = (instance_id, if torrent { -1 } else { -2 });
        if let Some((at, entry)) = self.auth.lock().unwrap_or_else(|e| e.into_inner()).get(&slot)
            && at.elapsed() < AUTH_TTL
        {
            return Ok(Some(entry.clone()));
        }
        let Some(row) = db::get_proxy_key(&self.db, instance_id).await? else { return Ok(None) };
        let Ok(key) = self.key.decrypt(&row.key_enc, &db::proxy_key_aad(instance_id)) else { return Ok(None) };
        let protocol = if torrent { "torrent" } else { "usenet" };
        let mut pairs = Vec::new();
        for link in db::links_for_instance(&self.db, instance_id).await?.into_iter().filter(|l| l.enabled) {
            if let Some(ix) = db::get(&self.db, link.indexer_id).await?.filter(|i| i.enabled && i.protocol == protocol)
            {
                pairs.push((ix, link));
            }
        }
        pairs.sort_by_key(|(ix, _)| ix.id);
        let entry = Arc::new(AuthEntry { key, pair: None, pairs });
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

    /// Mark a call to `ix` as answered. An indexer already healthy only has `last_ok_at` moved, at
    /// most once a minute, and keeps what `proxy_auth` remembered: writing (and forgetting) on
    /// every call made each search wait for the write lock (17 s was seen) and re-read
    /// every entry's key and links.
    async fn record_ok(&self, ix: &IndexerRow, now: i64) -> Result<(), sqlx::Error> {
        let healthy = ix.state == "ok" && ix.failures == 0 && ix.backoff_until.is_none() && ix.last_error.is_none();
        {
            let mut noted = self.ok_noted.lock().unwrap_or_else(|e| e.into_inner());
            if healthy && noted.get(&ix.id).is_some_and(|last| now - last < 60) {
                return Ok(());
            }
            noted.insert(ix.id, now);
        }
        db::record_ok(&self.db, ix.id, now).await?;
        if !healthy {
            self.invalidate_auth();
        }
        Ok(())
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
        let interval = Duration::from_millis(ix.min_interval_ms.max(0) as u64).max(self.pace(ix.id, crate::now()));
        if !interval.is_zero() {
            let at = {
                let mut next = limiter.next.lock().await;
                let now = Instant::now();
                let at = next.map_or(now, |t| t.max(now));
                if at - now > MAX_WAIT {
                    return Err(ProxyError::Backoff { retry_after: (at - now).as_secs() + 1, rate_limited: false });
                }
                *next = Some(at + interval);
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
            FetchError::Auth => {
                // Off until the next try: 1 h, 6 h, then 24 h after each refusal in a row.
                let step = match ix.auth_retries {
                    0 => 3600,
                    1 => 21_600,
                    _ => 86_400,
                };
                ("disabled", Some(now + step))
            }
            // A short wait is a burst limit: kept as advertised the first time, longer when it repeats.
            FetchError::RateLimited(Some(after)) if *after < BURST_BELOW_SECS => {
                ("degraded", Some(now + self.strike(ix.id, *after, now) as i64))
            }
            FetchError::RateLimited(after) => ("degraded", Some(now + after.unwrap_or(900).clamp(60, 86_400) as i64)),
            _ => {
                let n = (ix.failures + 1).clamp(1, 7) as u32;
                ("degraded", Some(now + (30i64 << n).min(3600)))
            }
        };
        if let Some(until) = until {
            let rate_limited = matches!(e, FetchError::RateLimited(_));
            self.backoffs.lock().unwrap_or_else(|e| e.into_inner()).insert(ix.id, (until, rate_limited));
        }
        // `error` names the HTTP status or Newznab error code; it never holds the URL (it carries the key).
        // `retry_after` is what the indexer advertised, `wait` what predatarr keeps to.
        let retry_after = if let FetchError::RateLimited(after) = e { *after } else { None };
        let wait = until.map(|u| u - now);
        tracing::warn!(indexer = ix.id, error = %e, code = e.code(), retry_after, wait, "indexer request failed");
        if matches!(e, FetchError::Auth) {
            // Told once when it goes off, not at every timed retry that is refused again.
            if ix.auth_retries == 0 {
                crate::notify::raise(crate::notify::Event::new(crate::notify::Kind::IndexerDisabled));
            }
            return db::record_auth_failure(&self.db, ix.id, e.code(), now).await;
        }

        // A wait of an hour or more, or none given: a daily quota, not a burst limit.
        if let FetchError::RateLimited(after) = e
            && after.is_none_or(|a| a >= 3_600)
        {
            self.learn_limit(ix, now).await?;
        }
        db::record_failure(&self.db, ix.id, e.code(), state, until).await
    }

    /// The indexer refused for its rate limit below the daily limit predatarr keeps to: what it let
    /// through today is its real limit, kept to from now on (spec §8.2). Only for a per-day unit,
    /// and only after enough calls that a burst limit cannot pass for a daily one.
    async fn learn_limit(&self, ix: &IndexerRow, now: i64) -> Result<(), sqlx::Error> {
        let (limit, unit) = ix.query_limit();
        if unit != db::LimitUnit::Day {
            return Ok(());
        }
        // The refused call was counted already.
        let allowed = db::used_in(&self.db, ix.id, now, "queries", unit).await? - 1;
        if allowed < LEARN_MIN || limit.is_some_and(|l| allowed >= l) {
            return Ok(());
        }
        if db::learn_query_limit(&self.db, ix.id, allowed, now).await? {
            tracing::info!(
                indexer = ix.id,
                learned = allowed,
                "the indexer rate limits below its daily limit; predatarr keeps to what it allowed"
            );
            self.invalidate_auth();
        }
        Ok(())
    }

    /// Count a rate-limit refusal that asked for a short wait of `after` seconds, and return how long
    /// the indexer is held back: the advertised time, or the run's floor when that is longer.
    ///
    /// A refusal that comes while the last one's wait still runs is the same refusal: nothing is
    /// asked during a wait, so it answers a call sent beside the refused one. Counted again, two
    /// calls refused in the same second made the indexer's ten seconds a minute.
    ///
    /// A first refusal that comes soon after the spacing of the last run ended shows the spacing is
    /// what kept the indexer quiet: it then stays four times as long, up to a day. With an hour
    /// each time, an indexer with a burst limit refused once every hour, day after day.
    fn strike(&self, id: i64, after: u64, now: i64) -> u64 {
        let mut throttles = self.throttles.lock().unwrap_or_else(|e| e.into_inner());
        let last = throttles.get(&id).copied();
        if let Some(t) = last.filter(|t| now < t.until) {
            let until = t.until.max(now + after.min(BURST_BELOW_SECS) as i64);
            throttles.insert(id, Throttle { until, ..t });
            return (until - now) as u64;
        }
        let (strikes, keep) = match last {
            Some(t) if now <= t.until + THROTTLE_RUN_SECS => (t.strikes.saturating_add(1), t.keep),
            Some(t) if now - t.at < t.keep * 2 => (1, (t.keep * 4).min(PACE_KEEP_MAX_SECS)),
            _ => (1, PACE_KEEP_SECS),
        };
        let wait = after.max(Throttle::floor_secs(strikes));
        if throttles.len() < 1024 || last.is_some() {
            throttles.insert(id, Throttle { strikes, at: now, until: now + wait as i64, keep });
        }
        wait
    }

    /// Whether indexer `id` is in a run of short refusals at `now`.
    fn in_throttle_run(&self, id: i64, now: i64) -> bool {
        let throttles = self.throttles.lock().unwrap_or_else(|e| e.into_inner());
        throttles.get(&id).is_some_and(|t| now <= t.until + THROTTLE_RUN_SECS)
    }

    /// How far apart indexer `id`'s calls are kept because it refused bursts lately; zero when it
    /// did not. A run is remembered for as long again after its spacing ended, for [`Self::strike`].
    fn pace(&self, id: i64, now: i64) -> Duration {
        let mut throttles = self.throttles.lock().unwrap_or_else(|e| e.into_inner());
        match throttles.get(&id).copied() {
            Some(t) if now - t.at < t.keep => Throttle::pace(t.strikes),
            Some(t) if now - t.at >= t.keep * 2 => {
                throttles.remove(&id);
                Duration::ZERO
            }
            _ => Duration::ZERO,
        }
    }

    /// The backoff a failure of indexer `id` set and that still runs at `now`. A success does not
    /// end it: that call started before the failure. It ends with its time, or [`Self::forget_backoff`].
    fn backing_off(&self, id: i64, now: i64) -> Option<ProxyError> {
        let mut backoffs = self.backoffs.lock().unwrap_or_else(|e| e.into_inner());
        match backoffs.get(&id).copied() {
            Some((until, rate_limited)) if until > now => {
                Some(ProxyError::Backoff { retry_after: (until - now) as u64, rate_limited })
            }
            Some(_) => {
                backoffs.remove(&id);
                None
            }
            None => None,
        }
    }

    /// End indexer `id`'s backoff now: its connection changed, or a test of it was answered.
    pub fn forget_backoff(&self, id: i64) {
        self.throttles.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        self.backoffs.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    }

    async fn fetch(&self, target: &Target, job: &Job) -> Result<Stored, FetchError> {
        if job.kind == Kind::Caps {
            return self.probe_caps(target).await.map(Stored::Caps);
        }
        let (body, rate) = upstream::get_xml_rated(target, &job.query.upstream_pairs(), PAGE_CAP).await?;
        self.note_rate(&job.ix, rate);
        let mut page = xml::parse_page(&body).map_err(map_parse)?;
        if job.ix.protocol != "torrent" {
            page.releases.retain(|r| !xml::is_magnet(&r.link));
        }
        let aad = cache_link_aad(job.ix.id);
        for r in &mut page.releases {
            r.link = hex::encode(self.key.encrypt(r.link.as_bytes(), &aad));
        }
        Ok(Stored::Page(page))
    }

    /// Remember what an answer's headers said about the rate limit. With `use_reported_limits`, an
    /// answer that says nothing is left (`remaining` 0) holds the indexer back until the window
    /// resets (a minute to a day), as a refused call would, without making the call.
    fn note_rate(&self, ix: &IndexerRow, rate: upstream::RateHeaders) {
        if rate.is_empty() {
            return;
        }
        let now = crate::now();
        {
            let mut map = self.rated.lock().unwrap_or_else(|e| e.into_inner());
            if map.len() < 1024 || map.contains_key(&ix.id) {
                map.insert(
                    ix.id,
                    Rated {
                        limit: rate.limit,
                        remaining: rate.remaining,
                        reset_at: rate.reset_in(now).map(|s| now + s),
                        at: now,
                    },
                );
            }
        }
        if ix.use_reported_limits && rate.remaining == Some(0) {
            let wait = rate.reset_in(now).unwrap_or(900).clamp(60, 86_400);
            self.backoffs.lock().unwrap_or_else(|e| e.into_inner()).insert(ix.id, (now + wait, true));
        }
    }

    /// What indexer `id`'s last answer reported about its rate limit, if it did.
    pub fn rated(&self, id: i64) -> Option<Rated> {
        self.rated.lock().unwrap_or_else(|e| e.into_inner()).get(&id).copied()
    }

    // ---- download links -----------------------------------------------------------------------------

    /// A proxy link for one cached release, bound to an instance and an indexer, valid for
    /// [`LINK_TTL_SECS`]. It carries the release title (as the *arr saw it) for the request log, and
    /// the release's magnet, which the *arr never sees beside the link.
    pub fn mint_link(
        &self,
        instance_id: i64,
        indexer_id: i64,
        stored_link: &str,
        title: &str,
        magnet: Option<&str>,
        same: LinkSame<'_>,
    ) -> Option<String> {
        let url = self.stored_url(indexer_id, stored_link)?;
        let magnet = magnet.filter(|_| !xml::is_magnet(&url));
        self.mint(url, title, magnet, same, LINK_TTL_SECS, &dl_aad(instance_id, indexer_id))
    }

    /// A link for a release a client key asked for: bound to the client and the indexer, never valid
    /// on the *arr's paths (spec §5.11).
    pub fn mint_client_link(
        &self,
        client_id: i64,
        indexer_id: i64,
        stored_link: &str,
        title: &str,
        magnet: Option<&str>,
    ) -> Option<String> {
        let url = self.stored_url(indexer_id, stored_link)?;
        let magnet = magnet.filter(|_| !xml::is_magnet(&url));
        self.mint(url, title, magnet, LinkSame::default(), LINK_TTL_SECS, &client_dl_aad(client_id, indexer_id))
    }

    pub fn open_client_link(&self, client_id: i64, indexer_id: i64, token: &str) -> Result<OpenLink, LinkRefused> {
        self.open(token, &client_dl_aad(client_id, indexer_id))
    }

    /// Let a client key make a request if it has made fewer than `per_minute` in the last minute; else
    /// the seconds to wait. Bounded: a client holds at most 600 timestamps.
    pub fn client_allow(&self, client_id: i64, per_minute: usize) -> Result<(), u64> {
        let now = std::time::Instant::now();
        let mut all = self.client_hits.lock().unwrap_or_else(|e| e.into_inner());
        if all.len() > 1024 && !all.contains_key(&client_id) {
            all.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < Duration::from_secs(60)));
        }
        let q = all.entry(client_id).or_default();
        while q.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60)) {
            q.pop_front();
        }
        if q.len() >= per_minute.clamp(1, 600) {
            let wait = q.front().map_or(1, |t| 60u64.saturating_sub(now.duration_since(*t).as_secs()));
            return Err(wait.max(1));
        }
        q.push_back(now);
        Ok(())
    }

    /// Log a client key's request (spec §5.11).
    pub fn log_client_request(&self, r: RequestAdd, client_id: i64) {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if p.requests.len() >= REQUESTS_PENDING_MAX {
            p.requests_dropped += 1;
        } else {
            p.requests.push(Logged::Client(r, client_id));
        }
    }

    /// Record a release the *arr downloaded (spec §8.3.1). Written by `flush` after the answers
    /// logged before it, and dropped like a log row when the log falls far behind.
    pub fn log_grab_offer(&self, o: crate::db::grab_offers::OfferAdd) {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if p.requests.len() >= REQUESTS_PENDING_MAX {
            p.requests_dropped += 1;
        } else {
            p.requests.push(Logged::Offer(o));
        }
    }

    /// What a token holds, if it is genuine and for this pair and has not expired.
    pub fn open_link(&self, instance_id: i64, indexer_id: i64, token: &str) -> Result<OpenLink, LinkRefused> {
        self.open(token, &dl_aad(instance_id, indexer_id))
    }

    /// A link for one release of a manual search (`/api/v1/search`): bound to the indexer and to
    /// the signed-in API, never valid on `/torznab`. A release that is only a magnet has no file to
    /// link to; the page offers the magnet itself.
    pub fn mint_manual_link(&self, indexer_id: i64, stored_link: &str, title: &str) -> Option<String> {
        let url = self.stored_url(indexer_id, stored_link).filter(|u| !xml::is_magnet(u))?;
        self.mint(url, title, None, LinkSame::default(), MANUAL_LINK_TTL_SECS, &manual_dl_aad(indexer_id))
    }

    pub fn open_manual_link(&self, indexer_id: i64, token: &str) -> Option<OpenLink> {
        self.open(token, &manual_dl_aad(indexer_id)).ok()
    }

    /// The link of a cached release, unsealed.
    pub(crate) fn stored_url(&self, indexer_id: i64, stored_link: &str) -> Option<String> {
        let blob = hex::decode(stored_link)?;
        let url = self.key.decrypt(&blob, &cache_link_aad(indexer_id)).ok()?;
        String::from_utf8(url.to_vec()).ok()
    }

    fn mint(
        &self,
        url: String,
        title: &str,
        magnet: Option<&str>,
        same: LinkSame<'_>,
        ttl: i64,
        aad: &[u8],
    ) -> Option<String> {
        let payload = serde_json::to_vec(&LinkPayload {
            u: url,
            e: crate::now() + ttl,
            n: Some(title.chars().take(LINK_TITLE_MAX).collect()),
            m: magnet.map(str::to_owned),
            s: same.size.filter(|s| *s > 0),
            h: same
                .infohash
                .filter(|h| h.len() <= 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase),
            o: same.original_title.filter(|o| *o != title).map(|o| o.chars().take(LINK_TITLE_MAX).collect()),
            v: same.via.filter(|v| v.len() <= 16 && v.bytes().all(|b| b.is_ascii_lowercase())).map(str::to_owned),
            f: same.film.map(|w| (w.tmdb, w.imdb)),
        })
        .ok()?;
        Some(hex::encode(self.key.encrypt(&payload, aad)))
    }

    fn open(&self, token: &str, aad: &[u8]) -> Result<OpenLink, LinkRefused> {
        if token.len() > MAX_TOKEN {
            return Err(LinkRefused::Forged);
        }
        let blob = hex::decode(token).ok_or(LinkRefused::Forged)?;
        let plain = self.key.decrypt(&blob, aad).map_err(|_| LinkRefused::Forged)?;
        let p: LinkPayload = serde_json::from_slice(&plain).map_err(|_| LinkRefused::Forged)?;
        if p.e > crate::now() {
            Ok(OpenLink {
                url: p.u,
                title: p.n,
                magnet: p.m,
                size: p.s,
                infohash: p.h,
                original_title: p.o,
                via: p.v,
                film: p.f.map(|(tmdb, imdb)| Wanted { tmdb, imdb }),
            })
        } else {
            Err(LinkRefused::Expired { title: p.n })
        }
    }

    pub fn http(&self) -> &HttpClient {
        &self.http
    }
}

/// What a link carries to find its release on another indexer (spec §5.9).
#[derive(Debug, Clone, Copy, Default)]
pub struct LinkSame<'a> {
    pub size: Option<u64>,
    pub infohash: Option<&'a str>,
    pub original_title: Option<&'a str>,
    /// The title source of the extra search that brought the release, if one did (spec §7.3).
    pub via: Option<&'a str>,
    /// The film the *arr will take the release for (spec §5.7.1).
    pub film: Option<Wanted>,
}

/// A rate limit an indexer reported in its answer's headers (spec §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rated {
    pub limit: Option<i64>,
    pub remaining: Option<i64>,
    /// Unix time the window resets, when the answer said.
    pub reset_at: Option<i64>,
    /// When the answer came.
    pub at: i64,
}

/// What a genuine download link holds.
pub struct OpenLink {
    /// The upstream URL.
    pub url: String,
    /// The release title it names.
    pub title: Option<String>,
    /// The release's magnet, for when the file cannot be had.
    pub magnet: Option<String>,
    /// What identifies the release elsewhere (spec §5.9); `None` in older links.
    pub size: Option<u64>,
    pub infohash: Option<String>,
    /// The indexer's own title when the answer carried a renamed one.
    pub original_title: Option<String>,
    /// The title source of the extra search that brought the release.
    pub via: Option<String>,
    /// The film the *arr takes the release for (spec §5.7.1); `None` in older links and for series.
    pub film: Option<Wanted>,
}

/// Why a download link does not open.
pub enum LinkRefused {
    /// Not a link predatarr made for this pair: someone is guessing.
    Forged,
    /// A link predatarr made, used too late. Only its holder has it, and the *arr may well keep one
    /// that long, so this is no attempt at anything.
    Expired { title: Option<String> },
}

/// Most characters of a release title a download link carries.
const LINK_TITLE_MAX: usize = 300;
/// Longest token that opens: above any made from a longest link, title and magnet, or the *arr's
/// own link would count as a forged one.
const MAX_TOKEN: usize = 16_384;

#[derive(Serialize, Deserialize)]
struct LinkPayload {
    u: String,
    e: i64,
    /// The release title; absent in links minted before the request log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    n: Option<String>,
    /// The release's magnet, when it has one beside a file link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    m: Option<String>,
    /// The release's size and info hash, and the indexer's own title when the answer renamed it:
    /// what finds the same release on another indexer (spec §5.9). Absent in older links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    h: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    o: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    v: Option<String>,
    /// The TMDB and IMDb id of the film the release is taken for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    f: Option<(Option<i64>, Option<i64>)>,
}

/// The first byte of a cache body that [`Indexers::pack`] wrote. Bodies from before are the JSON
/// of the answer itself, so they start with `{`.
const BODY_SEALED: u8 = 1;

impl Indexers {
    /// The cache body of an answer: its JSON with the release links in the clear, compressed, and
    /// encrypted as one (AAD `cachebody:<indexer>:<cache key>`, so a body only opens as the entry
    /// it was written for). Each link encrypted on its own was hex of random bytes, half of every
    /// release, and kept the bodies from compressing below a third; whole, they shrink to about a
    /// twelfth, and nothing in the clear reaches the disk either way. Compressing first shows only
    /// a body's length, which the indexer's own answer decides. `None` when a link does not
    /// decrypt or the JSON passes `MAX_ENTRY_BYTES`: the answer is then not stored.
    fn pack(&self, indexer_id: i64, key: &[u8; 32], stored: &Stored) -> Option<Vec<u8>> {
        use std::io::Write;
        let mut plain = stored.clone();
        if let Stored::Page(p) = &mut plain {
            let aad = cache_link_aad(indexer_id);
            for r in &mut p.releases {
                let url = self.key.decrypt(&hex::decode(&r.link)?, &aad).ok()?;
                r.link = String::from_utf8(url.to_vec()).ok()?;
            }
        }
        let json = zeroize::Zeroizing::new(serde_json::to_vec(&plain).ok()?);
        if json.len() > MAX_ENTRY_BYTES {
            return None;
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(json.len() / 8), flate2::Compression::default());
        z.write_all(&json).ok()?;
        let compressed = zeroize::Zeroizing::new(z.finish().ok()?);
        let mut body = vec![BODY_SEALED];
        body.extend(self.key.encrypt(&compressed, &cache_body_aad(indexer_id, key)));
        Some(body)
    }

    /// The answer back from a cache body, its links encrypted again as the rest of the proxy
    /// keeps them; `None` for a body that does not open (another key, damage), which then counts
    /// as no entry.
    fn unpack(&self, indexer_id: i64, key: &[u8; 32], body: &[u8]) -> Option<Stored> {
        use std::io::Read;
        let sealed = match body.split_first() {
            Some((b'{', _)) => return serde_json::from_slice(body).ok(),
            Some((&BODY_SEALED, sealed)) => sealed,
            _ => return None,
        };
        let compressed = self.key.decrypt(sealed, &cache_body_aad(indexer_id, key)).ok()?;
        let mut json = zeroize::Zeroizing::new(Vec::with_capacity(compressed.len() * 8));
        flate2::read::ZlibDecoder::new(compressed.as_slice())
            .take(MAX_ENTRY_BYTES as u64 + 1)
            .read_to_end(&mut json)
            .ok()?;
        if json.len() > MAX_ENTRY_BYTES {
            return None;
        }
        let mut stored: Stored = serde_json::from_slice(&json).ok()?;
        if let Stored::Page(p) = &mut stored {
            let aad = cache_link_aad(indexer_id);
            for r in &mut p.releases {
                r.link = hex::encode(self.key.encrypt(r.link.as_bytes(), &aad));
            }
        }
        Some(stored)
    }
}

fn cache_body_aad(indexer_id: i64, key: &[u8; 32]) -> Vec<u8> {
    format!("cachebody:{indexer_id}:{}", hex::encode(key)).into_bytes()
}

fn cache_link_aad(indexer_id: i64) -> Vec<u8> {
    format!("cachelink:{indexer_id}").into_bytes()
}

fn client_dl_aad(client_id: i64, indexer_id: i64) -> Vec<u8> {
    format!("dl-client:{client_id}:{indexer_id}").into_bytes()
}

fn dl_aad(instance_id: i64, indexer_id: i64) -> Vec<u8> {
    format!("dl:{instance_id}:{indexer_id}").into_bytes()
}

fn manual_dl_aad(indexer_id: i64) -> Vec<u8> {
    format!("manualdl:{indexer_id}").into_bytes()
}

fn caps_query() -> Query {
    Query::parse(&[("t".to_owned(), "caps".to_owned())]).expect("a bare caps query is valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn indexers_on_the_local_network_are_told_apart() {
        let local = |u: &'static str| async move { on_local_network(&Url::parse(u).unwrap()).await };
        assert_eq!(local("http://127.0.0.1:9696/1/").await, Some(true));
        assert_eq!(local("http://192.168.0.2:9117/api/v2.0/indexers/x/results/torznab/").await, Some(true));
        assert_eq!(local("http://localhost:9696/").await, Some(true), "a name that resolves locally");
        assert_eq!(local("https://203.0.113.9/").await, Some(false));
        assert_eq!(local("https://name.invalid/").await, None, "a name that doesn't resolve");
    }

    #[tokio::test]
    async fn an_answer_about_the_local_network_holds_for_that_base_url() {
        let ix = service().await;
        let row = |base: &str| IndexerRow { id: 1, base_url: base.to_owned(), ..test_row() };
        let (public, local) = ("https://203.0.113.9/", "http://192.168.0.2/");
        assert!(!ix.is_local(&row(public), &Url::parse(public).unwrap()).await);
        // Still the same URL, whatever the name would answer now.
        assert!(!ix.is_local(&row(public), &Url::parse(local).unwrap()).await);
        assert!(ix.is_local(&row(local), &Url::parse(local).unwrap()).await, "a changed URL is looked up again");
    }

    #[tokio::test]
    async fn a_public_indexers_links_never_get_the_trusting_client() {
        let ix = service().await;
        let row = IndexerRow { id: 1, base_url: "https://203.0.113.9/".to_owned(), ..test_row() };
        for link in ["https://203.0.113.9/get/1", "https://elsewhere.example/get/1"] {
            assert!(ix.download_client(&row, link).await.unwrap().1, "{link}");
        }
        let row = IndexerRow { id: 2, base_url: "http://192.168.0.2/".to_owned(), ..test_row() };
        assert!(!ix.download_client(&row, "http://192.168.0.3/get/1").await.unwrap().1);
    }

    /// The proxy resolves a proxied indexer's name. Asking this host's resolver too would show the
    /// name to the network the proxy is there to hide it from.
    #[tokio::test]
    async fn a_proxied_indexers_name_is_not_looked_up_here() {
        let ix = service().await;
        let proxy = crate::proxy::Endpoint::parse("http://127.0.0.1:3128").unwrap();
        let sealed = crate::proxy::seal(&ix.key, 7, &proxy);
        let row = IndexerRow {
            id: 1,
            base_url: "http://localhost:9696/".to_owned(),
            proxy_id: Some(7),
            proxy_url_enc: Some(sealed),
            ..test_row()
        };
        let (_, public_only) = ix.download_client(&row, "http://localhost:9696/get/1").await.unwrap();
        assert!(public_only, "this host's answer for the name says nothing about the proxy's view");
        assert!(ix.on_lan.lock().unwrap().is_empty(), "the name was looked up on this host");
    }

    #[tokio::test]
    async fn a_proxy_that_cannot_be_used_is_not_replaced_by_a_direct_connection() {
        let ix = service().await;
        let row = IndexerRow { id: 1, legacy_proxy_url_enc: Some(vec![1]), ..test_row() };
        assert!(ix.download_client(&row, "https://elsewhere.example/get/1").await.is_none());
    }

    fn test_row() -> IndexerRow {
        IndexerRow {
            id: 1,
            name: "ix".into(),
            protocol: "usenet".into(),
            base_url: "https://203.0.113.9/".into(),
            api_path: "/api".into(),
            api_key_enc: vec![],
            allow_http: false,
            enabled: true,
            priority: 25,
            timeout_s: 20,
            caps_json: None,
            caps_fetched_at: None,
            state: "ok".into(),
            failures: 0,
            auth_retries: 0,
            backoff_until: None,
            last_error: None,
            last_ok_at: None,
            queries_per_day: None,
            queries_unit: "day".to_owned(),
            grabs_unit: "day".to_owned(),
            use_reported_limits: false,
            grabs_per_day: None,
            min_interval_ms: 0,
            max_concurrent: 2,
            proxy_id: None,
            proxy_url_enc: None,
            legacy_proxy_url_enc: None,
            rss_prefetch_minutes: None,
            cache_max_age_minutes: None,
            ignores_ids: false,
            learned_queries_per_day: None,
            learned_at: None,
            account_ends_on: None,
            identify_as_sonarr: false,
            multi_languages_json: "[]".to_owned(),
            sonarr_version: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    /// Two calls sent together are refused together. Counted as a run of two, the ten seconds the
    /// indexer asked for became a minute.
    #[tokio::test]
    async fn calls_refused_together_count_as_one_refusal() {
        let ix = service().await;
        assert_eq!(ix.strike(1, 10, 1_000), 10);
        assert_eq!(ix.strike(1, 10, 1_000), 10, "the call beside it, refused in the same second");
        assert_eq!(ix.strike(1, 10, 1_004), 10, "a slower one: ten seconds from its own answer");
        assert_eq!(ix.pace(1, 1_004), Duration::from_millis(500), "still the first of a run");
        assert_eq!(ix.strike(1, 10, 1_014), 60, "refused again once the wait was over: the run goes on");
        assert_eq!(ix.pace(1, 1_014), Duration::from_secs(1));
    }

    /// An indexer with a burst limit refused once an hour: each time the hour of spaced calls ended.
    #[tokio::test]
    async fn spacing_lasts_longer_when_the_refusals_return_as_it_ends() {
        let ix = service().await;
        let (hour, spaced) = (3_600, Duration::from_millis(500));
        ix.strike(1, 10, 0);
        assert_eq!(ix.pace(1, hour - 1), spaced);
        assert_eq!(ix.pace(1, hour), Duration::ZERO, "an hour after the refusal");
        ix.strike(1, 10, hour + 60);
        assert_eq!(ix.pace(1, 5 * hour + 59), spaced, "four hours this time");
        assert_eq!(ix.pace(1, 5 * hour + 60), Duration::ZERO);
        ix.strike(1, 10, 5 * hour + 120);
        ix.strike(1, 10, 22 * hour);
        assert_eq!(ix.pace(1, 46 * hour - 1), spaced, "a day at most");
        assert_eq!(ix.pace(1, 46 * hour), Duration::ZERO);
        // Quiet for as long again: the indexer starts over.
        assert_eq!(ix.pace(1, 70 * hour), Duration::ZERO);
        ix.strike(1, 10, 70 * hour);
        assert_eq!(ix.pace(1, 71 * hour - 1), spaced);
        assert_eq!(ix.pace(1, 71 * hour), Duration::ZERO, "an hour again");
    }

    async fn service() -> Arc<Indexers> {
        crate::tls::install_provider();
        let db = crate::db::open_memory().await.unwrap();
        Indexers::new(db, Arc::new(SecretKey::from_bytes([7; 32])), HttpClient::new(None).unwrap())
    }

    /// A search answer as the proxy keeps it, its links encrypted the way `fetch` leaves them.
    fn answer(ix: &Indexers, indexer_id: i64, n: usize) -> Stored {
        let aad = cache_link_aad(indexer_id);
        let releases = (0..n)
            .map(|i| {
                let id = hex::encode(crate::secrets::random_bytes::<20>());
                let url =
                    format!("https://api.indexer.example/api?t=get&id={id}&apikey=0123456789abcdef0123456789abcdef");
                xml::Release {
                    title: format!(
                        "Some.Show.S0{}E{:02}.German.DL.1080p.WEB.h264-GROUP{}",
                        i % 9 + 1,
                        i % 24 + 1,
                        i % 7
                    ),
                    guid: format!("https://api.indexer.example/details/{id}"),
                    link: hex::encode(ix.key.encrypt(url.as_bytes(), &aad)),
                    pub_date: Some("Sun, 25 Oct 2026 21:14:09 +0000".into()),
                    size: 1_500_000_000 + i as u64 * 7_919,
                    categories: vec![5000, 5040],
                    comments: None,
                    attrs: vec![("grabs".into(), (i * 3).to_string()), ("tvdbid".into(), "81189".into())],
                }
            })
            .collect();
        Stored::Page(Page { offset: 0, total: n as u64, releases })
    }

    fn links(ix: &Indexers, indexer_id: i64, s: &Stored) -> Vec<String> {
        let Stored::Page(p) = s else { panic!("not a page") };
        let aad = cache_link_aad(indexer_id);
        p.releases
            .iter()
            .map(|r| String::from_utf8(ix.key.decrypt(&hex::decode(&r.link).unwrap(), &aad).unwrap().to_vec()).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn cache_bodies_are_sealed_compressed_and_open_again() {
        let ix = service().await;
        let key = [3u8; 32];
        let stored = answer(&ix, 4, 100);
        let json = serde_json::to_vec(&stored).unwrap();
        let body = ix.pack(4, &key, &stored).unwrap();
        println!("{} bytes of JSON stored as {}", json.len(), body.len());
        // Was the JSON with every link encrypted on its own: no smaller.
        assert!(body.len() * 8 < json.len(), "{} bytes of JSON stored as {}", json.len(), body.len());
        assert_eq!(body[0], BODY_SEALED);
        let plain = String::from_utf8_lossy(&body);
        assert!(!plain.contains("apikey") && !plain.contains("Some.Show"), "nothing is in the clear");

        let back = ix.unpack(4, &key, &body).unwrap();
        assert_eq!(links(&ix, 4, &back), links(&ix, 4, &stored), "the same links, encrypted again");
        let (Stored::Page(a), Stored::Page(b)) = (&back, &stored) else { unreachable!() };
        assert_eq!(
            a.releases.iter().map(|r| &r.title).collect::<Vec<_>>(),
            b.releases.iter().map(|r| &r.title).collect::<Vec<_>>()
        );
        assert_eq!((a.offset, a.total), (b.offset, b.total));

        // A body opens only as the entry it was written for.
        assert!(ix.unpack(4, &[4u8; 32], &body).is_none(), "another cache key");
        assert!(ix.unpack(5, &key, &body).is_none(), "another indexer");
        let mut damaged = body.clone();
        *damaged.last_mut().unwrap() ^= 1;
        assert!(ix.unpack(4, &key, &damaged).is_none(), "a damaged body");
    }

    /// Bodies stored before were the JSON itself, and still open.
    #[tokio::test]
    async fn cache_bodies_from_before_still_open() {
        let ix = service().await;
        let stored = answer(&ix, 4, 3);
        let old = serde_json::to_vec(&stored).unwrap();
        assert_eq!(old[0], b'{');
        let back = ix.unpack(4, &[3u8; 32], &old).unwrap();
        assert_eq!(links(&ix, 4, &back), links(&ix, 4, &stored));
        let caps = Stored::Caps(Caps::default());
        let body = ix.pack(4, &[3u8; 32], &caps).unwrap();
        assert!(matches!(ix.unpack(4, &[3u8; 32], &body), Some(Stored::Caps(_))));
    }

    /// A link that does not decrypt (another key) keeps the answer out of the cache.
    #[tokio::test]
    async fn an_answer_with_a_foreign_link_is_not_stored() {
        let ix = service().await;
        let stored = answer(&ix, 4, 3);
        assert!(ix.pack(5, &[3u8; 32], &stored).is_none());
    }
}
