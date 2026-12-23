//! The one place that owns the live session registry. It is built from the configured providers and
//! rebuilt when they change; a rebuild ends the streams running on the old settings, so the limits
//! cannot be exceeded by two registries and no stream keeps using a provider that was removed.

use std::sync::Arc;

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

struct Built {
    fingerprint: [u8; 32],
    sessions: Arc<Sessions<TlsDialer>>,
    /// The fetcher the sessions use, for checks that ask the same providers (indexer-proxy spec §5.8).
    fetcher: Arc<Fetcher<TlsDialer>>,
    /// The providers it was built from, in the order they are asked.
    names: Vec<String>,
    /// Some provider can be asked. Without one only what is saved on this server plays.
    usable: bool,
    built_at: i64,
}

pub struct Hub {
    limits: Limits,
    fetch: FetchConfig,
    /// The cap on what is served to players and downloads (docs/specs/streaming.md §36).
    serve: crate::usenet::throttle::Throttle,
    built: Mutex<Option<Built>>,
    /// Where the providers' counted bytes are kept (docs/specs/streaming.md §37).
    store: std::sync::OnceLock<sqlx::SqlitePool>,
    /// The offline copies every fetcher reads first.
    local: std::sync::OnceLock<Arc<dyn LocalArticles>>,
    /// Ended sessions; it outlives a rebuild of the registry.
    history: Arc<History>,
}

/// The hub as the AI API shows it.
#[derive(Debug, Serialize)]
pub struct HubDiag {
    /// Whether a registry exists (it is built on the first start, from the enabled providers).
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
/// of it so a changed password rebuilds the registry; the digest itself is never shown.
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
            store: std::sync::OnceLock::new(),
            local: std::sync::OnceLock::new(),
            history: Arc::new(History::default()),
        })
    }

    /// The session registry for `providers`, built or rebuilt as needed.
    pub async fn sessions(&self, providers: &[ProviderConfig]) -> Result<Arc<Sessions<TlsDialer>>, HubError> {
        self.registry(providers, false).await
    }

    /// The session registry for a stream saved on this server: `providers` may be empty or unusable,
    /// since it asks none of them.
    pub async fn saved_sessions(&self, providers: &[ProviderConfig]) -> Result<Arc<Sessions<TlsDialer>>, HubError> {
        self.registry(providers, true).await
    }

    async fn registry(&self, providers: &[ProviderConfig], saved: bool) -> Result<Arc<Sessions<TlsDialer>>, HubError> {
        let lacking = if providers.is_empty() { HubError::NoProviders } else { HubError::Unusable };
        let print = fingerprint(providers);
        let mut built = self.built.lock().await;
        if let Some(b) = built.as_ref()
            && b.fingerprint == print
        {
            // The saved films playing on it go on: nothing about the providers changed.
            if !b.usable && !saved {
                return Err(lacking);
            }
            for p in providers {
                if let Some(q) = p.quota {
                    b.fetcher.reconfigure_quota(&p.name, q.limit_bytes, q.period_s);
                }
            }
            return Ok(Arc::clone(&b.sessions));
        }
        let mut carried = Vec::new();
        if let Some(old) = built.take() {
            old.sessions.stop_all("settings_changed");
            carried = old.fetcher.usage();
            self.save_usage(&old.fetcher);
        }
        if providers.is_empty() && !saved {
            return Err(lacking);
        }
        let (fetcher, errors) = build_fetcher(providers, self.fetch);
        fetcher.restore_usage(&carried);
        if let Some(local) = self.local.get() {
            fetcher.set_local(Arc::clone(local));
        }
        self.keep_usage(&fetcher);
        for (name, e) in &errors {
            tracing::warn!(provider = %name, error = %e, "usenet provider skipped");
        }
        let usable = errors.len() < providers.len();
        if !usable && !saved {
            return Err(lacking);
        }
        let sessions = Sessions::new(Arc::clone(&fetcher), self.limits, READAHEAD, Arc::clone(&self.history));
        sessions.spawn_reaper();
        *built = Some(Built {
            fingerprint: print,
            sessions: Arc::clone(&sessions),
            fetcher,
            names: providers.iter().map(|p| p.name.clone()).collect(),
            usable,
            built_at: crate::now(),
        });
        Ok(sessions)
    }

    /// The fetcher behind the session registry for `providers` (built as for a stream), for a check
    /// that asks the same providers through the same pools, proxies and breakers (indexer-proxy
    /// spec §5.8).
    pub async fn fetcher(&self, providers: &[ProviderConfig]) -> Result<Arc<Fetcher<TlsDialer>>, HubError> {
        self.sessions(providers).await?;
        let built = self.built.lock().await;
        built.as_ref().map(|b| Arc::clone(&b.fetcher)).ok_or(HubError::Unusable)
    }

    /// The registry as it is now, without building one.
    pub async fn current(&self) -> Option<Arc<Sessions<TlsDialer>>> {
        self.built.lock().await.as_ref().map(|b| Arc::clone(&b.sessions))
    }

    /// The registry, its providers, the fetcher's counters and the running sessions.
    /// The providers' pools (breakers, counters) without the sessions; `None` before the registry exists.
    pub async fn provider_snapshots(&self) -> Option<Vec<crate::usenet::fetch::ProviderSnapshot>> {
        self.built.lock().await.as_ref().map(|b| b.sessions.fetch_snapshot().providers)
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

    /// Stores the counts every minute for as long as the registry lives.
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

    pub async fn diagnostics(&self) -> HubDiag {
        let built = self.built.lock().await;
        let l = built.as_ref().map_or(self.limits, |b| b.sessions.limits());
        let limits = LimitsDiag {
            per_user: l.per_user,
            total: l.total,
            idle_s: l.idle.as_secs(),
            detach_grace_s: l.detach_grace.as_secs(),
            segment_cache_bytes: l.segment_cache,
            download_bytes_per_s: built.as_ref().map_or(0, |b| b.fetcher.throttle.rate()),
            serve_bytes_per_s: self.serve.rate(),
        };
        let history_len = self.history.len();
        match built.as_ref() {
            Some(b) => HubDiag {
                built: true,
                built_at: Some(b.built_at),
                providers: b.names.clone(),
                limits,
                fetch: Some(b.sessions.fetch_snapshot()),
                sessions: b.sessions.diagnostics(),
                history_len,
            },
            None => HubDiag {
                built: false,
                built_at: None,
                providers: Vec::new(),
                limits,
                fetch: None,
                sessions: Vec::new(),
                history_len,
            },
        }
    }

    /// One running session in full.
    pub async fn diagnose(&self, id: &str) -> Option<SessionDiag> {
        self.built.lock().await.as_ref()?.sessions.diagnose(id)
    }

    /// The sessions that ended, newest first.
    pub fn history(&self) -> Vec<serde_json::Value> {
        self.history.to_json()
    }

    /// The sessions that ended, newest first, each as `f` shows it.
    pub fn ended<T>(&self, f: impl Fn(&super::diag::Ended) -> T) -> Vec<T> {
        self.history.map(f)
    }

    /// Ends the streams of `owner` (a principal's `actor()`), and with them their cast links.
    pub async fn stop_owner(&self, owner: &str) {
        if let Some(sessions) = self.current().await {
            sessions.stop_owner(owner);
        }
    }

    /// Ends every stream (settings changed, shutdown).
    pub async fn drop_all(&self) {
        if let Some(old) = self.built.lock().await.take() {
            old.sessions.stop_all("settings_changed");
        }
    }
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
    async fn the_registry_is_reused_until_a_provider_changes() {
        let hub = Hub::new(Limits::default(), FetchConfig::default());
        assert_eq!(hub.sessions(&[]).await.err(), Some(HubError::NoProviders));
        assert!(hub.current().await.is_none());

        let a = hub.sessions(&[provider("main", "pw")]).await.unwrap();
        let b = hub.sessions(&[provider("main", "pw")]).await.unwrap();
        assert!(Arc::ptr_eq(&a, &b), "same settings, same registry");
        assert!(Arc::ptr_eq(&a, &hub.current().await.unwrap()));

        let c = hub.sessions(&[provider("main", "other")]).await.unwrap();
        assert!(!Arc::ptr_eq(&a, &c), "a changed password rebuilds");
        let mut bigger = provider("main", "other");
        bigger.max_connections = 6;
        assert!(!Arc::ptr_eq(&c, &hub.sessions(&[bigger]).await.unwrap()));

        hub.drop_all().await;
        assert!(hub.current().await.is_none());
    }

    #[tokio::test]
    async fn a_provider_that_cannot_be_used_is_reported_not_trusted() {
        let hub = Hub::new(Limits::default(), FetchConfig::default());
        let mut bad = provider("broken", "pw");
        bad.ca_pem = Some("not a certificate".into());
        assert_eq!(hub.sessions(&[bad]).await.err(), Some(HubError::Unusable));
        // One good provider is enough; the broken one is skipped.
        let mut bad = provider("broken", "pw");
        bad.ca_pem = Some("not a certificate".into());
        assert!(hub.sessions(&[bad, provider("main", "pw")]).await.is_ok());
    }

    #[tokio::test]
    async fn a_saved_film_needs_no_provider_and_outlives_who_asks_for_one() {
        let hub = Hub::new(Limits::default(), FetchConfig::default());
        let saved = hub.saved_sessions(&[]).await.unwrap();
        // What needs a provider is still refused, and does not end the film.
        assert_eq!(hub.sessions(&[]).await.err(), Some(HubError::NoProviders));
        assert_eq!(hub.fetcher(&[]).await.err(), Some(HubError::NoProviders));
        assert!(Arc::ptr_eq(&saved, &hub.saved_sessions(&[]).await.unwrap()));

        // The same with a provider that cannot be used.
        let bad = || {
            let mut p = provider("broken", "pw");
            p.ca_pem = Some("not a certificate".into());
            [p]
        };
        let saved = hub.saved_sessions(&bad()).await.unwrap();
        assert_eq!(hub.sessions(&bad()).await.err(), Some(HubError::Unusable));
        assert!(Arc::ptr_eq(&saved, &hub.saved_sessions(&bad()).await.unwrap()));

        // With a working one, everything shares one registry.
        let all = hub.sessions(&[provider("main", "pw")]).await.unwrap();
        assert!(Arc::ptr_eq(&all, &hub.saved_sessions(&[provider("main", "pw")]).await.unwrap()));
        // Its removal ends the streams that used it.
        assert_eq!(hub.sessions(&[]).await.err(), Some(HubError::NoProviders));
        assert!(hub.current().await.is_none());
    }

    #[test]
    fn the_fingerprint_separates_fields_and_hides_nothing_it_should_not() {
        let a = fingerprint(&[provider("ab", "c")]);
        let b = fingerprint(&[provider("a", "bc")]);
        assert_ne!(a, b, "field boundaries are part of the digest");
        assert_eq!(a, fingerprint(&[provider("ab", "c")]));
    }
}
