//! The proxy service: cache lookup, single-flight upstream calls, stale-if-error, the circuit
//! breaker and download links (spec §5, §7, §8.2). The HTTP layer lives in `http::routes::torznab`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::OnceCell;

use super::params::{Kind, Mode as QueryMode, Query};
use super::upstream::{self, CAPS_CAP, FetchError, PAGE_CAP, Target};
use super::xml::{self, Caps, Page, ParseError};
use crate::arr::{HttpClient, validate_base_url};
use crate::db::indexers::{self as db, CachePut, IndexerRow};
use crate::secrets::SecretKey;

pub const MAX_CACHE_BYTES: i64 = 256 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 5 * 1024 * 1024;
const LINK_TTL_SECS: i64 = 24 * 3600;
const JANITOR_SECS: u64 = 300;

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
}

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
        })
    }

    /// Trim the cache now and then (expired first, then least recently hit).
    pub fn start_janitor(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(JANITOR_SECS));
            loop {
                tick.tick().await;
                if let Err(e) = db::cache_trim(&me.db, MAX_CACHE_BYTES, crate::now()).await {
                    tracing::warn!(error = %e, "trimming the indexer cache failed");
                }
            }
        });
    }

    // ---- targets -------------------------------------------------------------------------------

    pub fn target(&self, ix: &IndexerRow) -> Option<Target> {
        let base = validate_base_url(&ix.base_url, ix.allow_http).ok()?;
        let plain = self.key.decrypt(&ix.api_key_enc, &db::api_key_aad(ix.id)).ok()?;
        let key = SecretString::from(String::from_utf8(plain.to_vec()).ok()?);
        Some(Target {
            base,
            api_path: ix.api_path.clone(),
            key,
            timeout: Duration::from_secs(ix.timeout_s.clamp(5, 25) as u64),
        })
    }

    /// Ask an indexer for its capabilities now, bypassing the cache (the GUI's Test button).
    pub async fn probe_caps(&self, target: &Target) -> Result<Caps, FetchError> {
        let body = upstream::get_xml(&self.http, target, &[("t", "caps".to_owned())], CAPS_CAP).await?;
        xml::parse_caps(&body).map_err(map_parse)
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

    // ---- the cache -------------------------------------------------------------------------------

    async fn cached(
        self: &Arc<Self>,
        ix: &IndexerRow,
        query: Query,
        kind: Kind,
    ) -> Result<(Arc<Stored>, Origin), ProxyError> {
        let key = query.cache_key(ix.id);
        let now = crate::now();
        let hit = db::cache_get(&self.db, &key, now).await?;
        let decoded = hit.as_ref().and_then(|r| serde_json::from_slice::<Stored>(&r.body).ok());
        if let (Some(row), Some(stored)) = (&hit, &decoded) {
            if now < row.fresh_until {
                return Ok((Arc::new(stored.clone()), Origin::Hit));
            }
            // RSS is polled on a timer: answer at once and refresh behind the scenes.
            if kind == Kind::Rss && now < row.fresh_until + (row.fresh_until - row.created_at) {
                let me = self.clone();
                let job = Job { ix: ix.clone(), query, kind };
                tokio::spawn(async move {
                    let _ = me.flight(key, &job).await;
                });
                return Ok((Arc::new(stored.clone()), Origin::Hit));
            }
        }
        let job = Job { ix: ix.clone(), query, kind };
        let (result, coalesced) = self.flight(key, &job).await;
        match result {
            Ok(stored) => Ok((stored, if coalesced { Origin::Coalesced } else { Origin::Miss })),
            // Each error costs the indexer minutes in the *arr: an older answer is better.
            Err(e) => match decoded {
                Some(stored) => Ok((Arc::new(stored), Origin::Stale)),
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
                let stored = self.upstream_call(job).await?;
                if let Err(e) = self.store(&key, job, &stored).await {
                    tracing::warn!(error = %e, "storing an indexer answer in the cache failed");
                }
                Ok(Arc::new(stored))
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
        match self.fetch(&target, job).await {
            Ok(stored) => {
                if let Stored::Caps(c) = &stored
                    && let Ok(json) = serde_json::to_string(c)
                {
                    db::put_caps(&self.db, ix.id, &json, now).await?;
                }
                db::record_ok(&self.db, ix.id, now).await?;
                Ok(stored)
            }
            Err(e) => {
                self.record_failure(ix, &e, now).await?;
                Err(ProxyError::Fetch(e))
            }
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
        tracing::warn!(indexer = ix.id, code = e.code(), "indexer request failed");
        db::record_failure(&self.db, ix.id, e.code(), state, until).await
    }

    async fn fetch(&self, target: &Target, job: &Job) -> Result<Stored, FetchError> {
        if job.kind == Kind::Caps {
            return self.probe_caps(target).await.map(Stored::Caps);
        }
        let body = upstream::get_xml(&self.http, target, &job.query.upstream_pairs(), PAGE_CAP).await?;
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
        let blob = hex::decode(stored_link).ok()?;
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
        let blob = hex::decode(token).ok()?;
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
