//! The one place that owns the running streams and the connections to the Usenet providers, which have
//! nothing to do with each other: a stream reads the offline copies on this server and its fetcher has
//! no provider to ask, while downloads and checks use a fetcher of their own, rebuilt when the
//! provider settings change.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::hash::Sha256;
use tokio::sync::Mutex;

use serde::Serialize;

use super::diag::{History, SessionDiag};
use super::session::{Limits, Sessions};
use crate::usenet::dialer::{ProviderConfig, TlsDialer, build_fetcher};
use crate::usenet::fetch::{FetchConfig, FetchSnapshot, Fetcher, LocalArticles};

/// Parts prefetched beyond a read (about 8 articles, roughly 6 MB).
const READAHEAD: u32 = 8;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HubError {
    #[error("no Usenet provider is set up")]
    NoProviders,
    #[error("no Usenet provider could be used")]
    Unusable,
}

/// The connections to the providers.
struct Built {
    fingerprint: [u8; 32],
    fetcher: Arc<Fetcher<TlsDialer>>,
    /// The providers it was built from, in the order they are asked.
    names: Vec<String>,
    built_at: i64,
}

pub struct Hub {
    limits: Limits,
    fetch: FetchConfig,
    /// The cap on what is served to players and downloads (docs/specs/streaming.md §36).
    serve: crate::usenet::throttle::Throttle,
    built: Mutex<Option<Built>>,
    /// The streams. Their fetcher is built without providers, so nothing is ever played from Usenet.
    sessions: std::sync::OnceLock<Arc<Sessions<TlsDialer>>>,
    /// The cap on what is downloaded from the providers, bytes per second; 0 = none.
    download_rate: AtomicU64,
    /// Where the providers' counted bytes are kept (docs/specs/streaming.md §37).
    store: std::sync::OnceLock<sqlx::SqlitePool>,
    /// The offline copies the streams read.
    local: std::sync::OnceLock<Arc<dyn LocalArticles>>,
    /// Ended sessions.
    history: Arc<History>,
}

/// The hub as the AI API shows it.
#[derive(Debug, Serialize)]
pub struct HubDiag {
    /// Whether the provider connections are set up (on the first download or check).
    pub built: bool,
    pub built_at: Option<i64>,
    pub providers: Vec<String>,
    pub limits: LimitsDiag,
    pub fetch: Option<FetchSnapshot>,
    pub sessions: Vec<SessionDiag>,
    pub history_len: usize,
}

#[derive(Debug, Serialize)]
pub struct LimitsDiag {
    pub per_user: usize,
    pub total: usize,
    pub idle_s: u64,
    pub detach_grace_s: u64,
    pub segment_cache_bytes: usize,
    /// Caps in bytes per second; 0 = none.
    pub download_bytes_per_s: u64,
    pub serve_bytes_per_s: u64,
}

/// A digest of everything about the providers that matters to a connection. The password is part
/// of it so a changed password rebuilds the connections; the digest itself is never shown.
fn fingerprint(providers: &[ProviderConfig]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in providers {
        for part in [
            p.name.as_str(),
            &p.host,
            &p.username,
            p.password.expose_secret(),
            p.ca_pem.as_deref().unwrap_or(""),
            p.proxy.as_deref().map_or("", |e| e.url()),
        ] {
            h.update(u64::try_from(part.len()).unwrap_or(0).to_be_bytes());
            h.update(part.as_bytes());
        }
        h.update(p.port.to_be_bytes());
        h.update(u64::try_from(p.max_connections).unwrap_or(0).to_be_bytes());
        h.update(u64::try_from(p.pipeline_depth).unwrap_or(0).to_be_bytes());
        h.update([u8::from(p.backup)]);
        // Whether there is a quota, not its size: a changed size is taken live.
        h.update([u8::from(p.quota.is_some())]);
    }
    h.finalize()
}

async fn write_usage(db: &sqlx::SqlitePool, usage: Vec<(String, u64, i64)>) {
    for (name, used, started) in usage {
        let used = i64::try_from(used).unwrap_or(i64::MAX);
        if let Err(e) = crate::db::usenet::save_usage(db, &name, used, started).await {
            tracing::warn!(error = %e, "a provider's data usage could not be stored");
        }
    }
}

impl Hub {
    pub fn new(limits: Limits, fetch: FetchConfig) -> Arc<Self> {
        Arc::new(Hub {
            limits,
            fetch,
            serve: crate::usenet::throttle::Throttle::new(),
            built: Mutex::new(None),
            sessions: std::sync::OnceLock::new(),
            download_rate: AtomicU64::new(0),
            store: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            history: Arc::new(History::default()),
        })
    }

    /// The streams. Everything they read is an offline copy on this server.
    pub fn sessions(&self) -> &Arc<Sessions<TlsDialer>> {
        self.sessions.get_or_init(|| {
            let (fetcher, _) = build_fetcher(&[], self.fetch);
            if let Some(local) = self.local.get() {
                fetcher.set_local(Arc::clone(local));
            }
            let sessions = Sessions::new(fetcher, self.limits, READAHEAD, Arc::clone(&self.history));
            sessions.spawn_reaper();
            sessions
        })
    }

    /// The fetcher for `providers`, built or rebuilt as needed: for downloads, and for the checks
    /// that ask the same providers through the same pools, proxies and breakers (indexer-proxy spec
    /// §5.8).
    pub async fn fetcher(&self, providers: &[ProviderConfig]) -> Result<Arc<Fetcher<TlsDialer>>, HubError> {
        let print = fingerprint(providers);
        let mut built = self.built.lock().await;
        if let Some(b) = built.as_ref()
            && b.fingerprint == print
        {
            for p in providers {
                if let Some(q) = p.quota {
                    b.fetcher.reconfigure_quota(&p.name, q.limit_bytes, q.period_s);
                }
            }
            return Ok(Arc::clone(&b.fetcher));
        }
        let mut carried = Vec::new();
        if let Some(old) = built.take() {
            carried = old.fetcher.usage();
            self.save_usage(&old.fetcher);
        }
        if providers.is_empty() {
            return Err(HubError::NoProviders);
        }
        let (fetcher, errors) = build_fetcher(providers, self.fetch);
        fetcher.restore_usage(&carried);
        fetcher.throttle.set_rate(self.download_rate.load(Ordering::Relaxed));
        self.keep_usage(&fetcher);
        for (name, e) in &errors {
            tracing::warn!(provider = %name, error = %e, "usenet provider skipped");
        }
        if errors.len() >= providers.len() {
            return Err(HubError::Unusable);
        }
        spawn_reaper(&fetcher);
        *built = Some(Built {
            fingerprint: print,
            fetcher: Arc::clone(&fetcher),
            names: providers.iter().map(|p| p.name.clone()).collect(),
            built_at: crate::now(),
        });
        Ok(fetcher)
    }

    /// Whether `fetcher` still belongs to the provider settings in force.
    pub async fn in_use(&self, fetcher: &Arc<Fetcher<TlsDialer>>) -> bool {
        self.built.lock().await.as_ref().is_some_and(|b| Arc::ptr_eq(&b.fetcher, fetcher))
    }

    /// Caps what is downloaded from the providers, in bytes per second (0 = no cap).
    pub async fn set_download_limit(&self, bytes_per_second: u64) {
        self.download_rate.store(bytes_per_second, Ordering::Relaxed);
        if let Some(b) = self.built.lock().await.as_ref() {
            b.fetcher.throttle.set_rate(bytes_per_second);
        }
    }

    /// The providers' pools (breakers, counters); `None` before the connections are set up.
    pub async fn provider_snapshots(&self) -> Option<Vec<crate::usenet::fetch::ProviderSnapshot>> {
        self.built.lock().await.as_ref().map(|b| b.fetcher.snapshot().providers)
    }

    /// Where the offline copies are read from. Once, at start.
    pub fn set_local(&self, local: Arc<dyn LocalArticles>) {
        let _ = self.local.set(local);
    }

    /// Where the providers' counted bytes are stored. Once, at start.
    pub fn set_store(&self, db: sqlx::SqlitePool) {
        let _ = self.store.set(db);
    }

    /// Writes what the fetcher counted, without waiting for it.
    fn save_usage(&self, fetcher: &Arc<Fetcher<TlsDialer>>) {
        let Some(db) = self.store.get().cloned() else { return };
        let usage = fetcher.usage();
        tokio::spawn(async move { write_usage(&db, usage).await });
    }

    /// Stores the counts every minute for as long as the fetcher lives.
    fn keep_usage(&self, fetcher: &Arc<Fetcher<TlsDialer>>) {
        let Some(db) = self.store.get().cloned() else { return };
        if fetcher.usage().is_empty() {
            return;
        }
        let weak = Arc::downgrade(fetcher);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
            tick.tick().await;
            loop {
                tick.tick().await;
                let Some(fetcher) = weak.upgrade() else { return };
                write_usage(&db, fetcher.usage()).await;
            }
        });
    }

    /// The cap on what is served to players and downloads.
    pub fn serve(&self) -> &crate::usenet::throttle::Throttle {
        &self.serve
    }

    /// The provider connections with their counters, and the running streams.
    pub async fn diagnostics(&self) -> HubDiag {
        let l = self.sessions().limits();
        let limits = LimitsDiag {
            per_user: l.per_user,
            total: l.total,
            idle_s: l.idle.as_secs(),
            detach_grace_s: l.detach_grace.as_secs(),
            segment_cache_bytes: l.segment_cache,
            download_bytes_per_s: self.download_rate.load(Ordering::Relaxed),
            serve_bytes_per_s: self.serve.rate(),
        };
        let built = self.built.lock().await;
        HubDiag {
            built: built.is_some(),
            built_at: built.as_ref().map(|b| b.built_at),
            providers: built.as_ref().map(|b| b.names.clone()).unwrap_or_default(),
            limits,
            fetch: built.as_ref().map(|b| b.fetcher.snapshot()),
            sessions: self.sessions().diagnostics(),
            history_len: self.history.len(),
        }
    }

    /// One running session in full.
    pub fn diagnose(&self, id: &str) -> Option<SessionDiag> {
        self.sessions().diagnose(id)
    }

    /// The sessions that ended, newest first.
    pub fn history(&self) -> Vec<serde_json::Value> {
        self.history.to_json()
    }

    /// The sessions that ended, newest first, each as `f` shows it.
    pub fn ended<T>(&self, f: impl Fn(&super::diag::Ended) -> T) -> Vec<T> {
        self.history.map(f)
    }

    /// Drops the provider connections: the settings changed. The next download or check sets them up
    /// again; streams use none and play on.
    pub async fn drop_connections(&self) {
        if let Some(old) = self.built.lock().await.take() {
            self.save_usage(&old.fetcher);
        }
    }
}

/// Closes idle connections every 15 seconds for as long as the fetcher lives.
fn spawn_reaper(fetcher: &Arc<Fetcher<TlsDialer>>) {
    let weak = Arc::downgrade(fetcher);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
        loop {
            tick.tick().await;
            let Some(fetcher) = weak.upgrade() else { return };
            fetcher.reap();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::SecretString;

    fn provider(name: &str, pass: &str) -> ProviderConfig {
        ProviderConfig {
            name: name.into(),
            host: "news.invalid".into(),
            port: 563,
            username: "u".into(),
            password: SecretString::from(pass),
            ca_pem: None,
            max_connections: 5,
            pipeline_depth: 2,
            backup: false,
            proxy: None,
            quota: None,
        }
    }

    #[tokio::test]
    async fn the_connections_are_reused_until_a_provider_changes() {
        let hub = Hub::new(Limits::default(), FetchConfig::default());
        assert_eq!(hub.fetcher(&[]).await.err(), Some(HubError::NoProviders));

        let a = hub.fetcher(&[provider("main", "pw")]).await.unwrap();
        let b = hub.fetcher(&[provider("main", "pw")]).await.unwrap();
        assert!(Arc::ptr_eq(&a, &b), "same settings, same connections");

        hub.set_download_limit(1_000).await;
        assert_eq!(a.throttle.rate(), 1_000);
        let c = hub.fetcher(&[provider("main", "other")]).await.unwrap();
        assert!(!Arc::ptr_eq(&a, &c), "a changed password rebuilds");
        assert_eq!(c.throttle.rate(), 1_000, "the cap outlives a rebuild");
        let mut bigger = provider("main", "other");
        bigger.max_connections = 6;
        assert!(!Arc::ptr_eq(&c, &hub.fetcher(&[bigger]).await.unwrap()));

        hub.drop_connections().await;
        assert!(hub.provider_snapshots().await.is_none());
    }

    #[tokio::test]
    async fn a_provider_that_cannot_be_used_is_reported_not_trusted() {
        let hub = Hub::new(Limits::default(), FetchConfig::default());
        let bad = || {
            let mut p = provider("broken", "pw");
            p.ca_pem = Some("not a certificate".into());
            p
        };
        assert_eq!(hub.fetcher(&[bad()]).await.err(), Some(HubError::Unusable));
        // One good provider is enough; the broken one is skipped.
        assert!(hub.fetcher(&[bad(), provider("main", "pw")]).await.is_ok());
    }

    #[tokio::test]
    async fn streams_have_no_provider_to_ask_whatever_the_settings_say() {
        let hub = Hub::new(Limits::default(), FetchConfig::default());
        hub.fetcher(&[provider("main", "pw")]).await.unwrap();
        let streams = Arc::clone(hub.sessions());
        assert!(streams.fetch_snapshot().providers.is_empty());
        hub.drop_connections().await;
        assert!(Arc::ptr_eq(&streams, hub.sessions()), "changed providers end no stream");
    }

    #[test]
    fn the_fingerprint_separates_fields_and_hides_nothing_it_should_not() {
        let a = fingerprint(&[provider("ab", "c")]);
        let b = fingerprint(&[provider("a", "bc")]);
        assert_ne!(a, b, "field boundaries are part of the digest");
        assert_eq!(a, fingerprint(&[provider("ab", "c")]));
    }
}
