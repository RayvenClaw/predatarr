//! The one place that owns the live session registry. It is built from the configured providers and
//! rebuilt when they change; a rebuild ends the streams running on the old settings, so the limits
//! cannot be exceeded by two registries and no stream keeps using a provider that was removed.

use std::sync::Arc;

use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use super::session::{Limits, Sessions};
use crate::usenet::dialer::{ProviderConfig, TlsDialer, build_fetcher};
use crate::usenet::fetch::FetchConfig;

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
}

pub struct Hub {
    limits: Limits,
    fetch: FetchConfig,
    built: Mutex<Option<Built>>,
}

/// A digest of everything about the providers that matters to a connection. The password is part
/// of it so a changed password rebuilds the registry; the digest itself is never shown.
fn fingerprint(providers: &[ProviderConfig]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in providers {
        for part in
            [p.name.as_str(), &p.host, &p.username, p.password.expose_secret(), p.ca_pem.as_deref().unwrap_or("")]
        {
            h.update(u64::try_from(part.len()).unwrap_or(0).to_be_bytes());
            h.update(part.as_bytes());
        }
        h.update(p.port.to_be_bytes());
        h.update(u64::try_from(p.max_connections).unwrap_or(0).to_be_bytes());
        h.update(u64::try_from(p.pipeline_depth).unwrap_or(0).to_be_bytes());
        h.update([u8::from(p.backup)]);
    }
    h.finalize().into()
}

impl Hub {
    pub fn new(limits: Limits, fetch: FetchConfig) -> Arc<Self> {
        Arc::new(Hub { limits, fetch, built: Mutex::new(None) })
    }

    /// The session registry for `providers`, built or rebuilt as needed.
    pub async fn sessions(&self, providers: &[ProviderConfig]) -> Result<Arc<Sessions<TlsDialer>>, HubError> {
        if providers.is_empty() {
            self.drop_all().await;
            return Err(HubError::NoProviders);
        }
        let print = fingerprint(providers);
        let mut built = self.built.lock().await;
        if let Some(b) = built.as_ref()
            && b.fingerprint == print
        {
            return Ok(Arc::clone(&b.sessions));
        }
        if let Some(old) = built.take() {
            old.sessions.stop_all();
        }
        let (fetcher, errors) = build_fetcher(providers, self.fetch);
        for (name, e) in &errors {
            tracing::warn!(provider = %name, error = %e, "usenet provider skipped");
        }
        if errors.len() == providers.len() {
            return Err(HubError::Unusable);
        }
        let sessions = Sessions::new(fetcher, self.limits, READAHEAD);
        sessions.spawn_reaper();
        *built = Some(Built { fingerprint: print, sessions: Arc::clone(&sessions) });
        Ok(sessions)
    }

    /// The registry as it is now, without building one.
    pub async fn current(&self) -> Option<Arc<Sessions<TlsDialer>>> {
        self.built.lock().await.as_ref().map(|b| Arc::clone(&b.sessions))
    }

    /// Ends every stream (settings changed, shutdown).
    pub async fn drop_all(&self) {
        if let Some(old) = self.built.lock().await.take() {
            old.sessions.stop_all();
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

    #[test]
    fn the_fingerprint_separates_fields_and_hides_nothing_it_should_not() {
        let a = fingerprint(&[provider("ab", "c")]);
        let b = fingerprint(&[provider("a", "bc")]);
        assert_ne!(a, b, "field boundaries are part of the digest");
        assert_eq!(a, fingerprint(&[provider("ab", "c")]));
    }
}
