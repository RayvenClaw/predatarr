//! The production [`Dialer`]: verified TLS to a provider, then login. Also builds a [`Fetcher`] from
//! the configured providers (primaries first, then backups).

use std::sync::Arc;

use tokio_rustls::client::TlsStream;

use super::client::{ClientError, Connection, Timeouts};
use super::connect::{ConnectError, connect_via, tls_config};
use super::fetch::{FetchConfig, Fetcher, ProviderSlot, SlotPolicy};
use super::pool::{Dialer, Pool, PoolConfig};
use crate::proxy::{self, Endpoint};
use crate::secrets::SecretString;

/// A provider as configured (the settings page, decrypted for use).
#[derive(Debug)]
pub struct ProviderConfig {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: SecretString,
    /// Extra CA certificates (PEM) for a private server.
    pub ca_pem: Option<String>,
    pub max_connections: usize,
    /// `BODY` commands in flight per connection (1–4).
    pub pipeline_depth: usize,
    /// Backups are asked only when the primaries lack an article.
    pub backup: bool,
    /// Every connection goes through this proxy (Settings → Proxies), or fails.
    pub proxy: Option<Arc<Endpoint>>,
    /// A data quota per period (docs/specs/streaming.md §37).
    pub quota: Option<super::quota::QuotaConfig>,
}

pub struct TlsDialer {
    host: String,
    port: u16,
    username: String,
    password: SecretString,
    config: Arc<rustls::ClientConfig>,
    proxy: Option<Arc<Endpoint>>,
    timeouts: Timeouts,
}

impl TlsDialer {
    pub fn new(p: &ProviderConfig) -> Result<Self, ConnectError> {
        Ok(TlsDialer {
            host: p.host.clone(),
            port: p.port,
            username: p.username.clone(),
            password: SecretString::from(p.password.expose_secret()),
            config: tls_config(p.ca_pem.as_deref().map(str::as_bytes))?,
            proxy: p.proxy.clone(),
            timeouts: Timeouts::default(),
        })
    }
}

impl Dialer for TlsDialer {
    type Stream = TlsStream<proxy::Stream>;

    async fn dial(&self) -> Result<Connection<Self::Stream>, ClientError> {
        let tls =
            connect_via(self.proxy.as_deref(), &self.host, self.port, &self.config).await.map_err(|e| match e {
                ConnectError::Timeout => ClientError::Timeout,
                _ => ClientError::Io(std::io::ErrorKind::ConnectionRefused),
            })?;
        Connection::open(tls, Some((&self.username, self.password.expose_secret())), self.timeouts).await
    }
}

/// A fetcher over `providers`. A provider with a bad CA is skipped and named in the error list, so
/// one broken entry does not take the others down.
pub fn build_fetcher(
    providers: &[ProviderConfig],
    cfg: FetchConfig,
) -> (Arc<Fetcher<TlsDialer>>, Vec<(String, ConnectError)>) {
    let mut ordered: Vec<&ProviderConfig> = providers.iter().collect();
    ordered.sort_by_key(|p| p.backup); // primaries (false) first; the sort is stable
    let mut slots = Vec::new();
    let mut policy = Vec::new();
    let mut errors = Vec::new();
    for p in ordered {
        match TlsDialer::new(p) {
            Ok(d) => {
                slots.push(ProviderSlot {
                    name: p.name.clone(),
                    pool: Pool::named(&p.name, d, PoolConfig::new(p.max_connections.clamp(1, 100))),
                });
                policy.push(SlotPolicy {
                    backup: p.backup,
                    quota: p.quota.map(|q| Arc::new(super::quota::Quota::new(q))),
                });
            }
            Err(e) => errors.push((p.name.clone(), e)),
        }
    }
    let fetcher = Fetcher::new(slots, cfg);
    fetcher.set_policy(policy);
    (fetcher, errors)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    use super::*;
    use crate::usenet::mock::MockServer;
    use crate::usenet::pool::Priority;

    /// A TLS front for a mock server; returns the port and the CA to trust.
    async fn tls_front(mock: &Arc<MockServer>, user_pass: Option<(&str, &str)>) -> (u16, String) {
        crate::tls::install_provider();
        let (cert_pem, key_pem) = crate::tls::generate(&["localhost".to_owned()]).unwrap();
        let certs: Vec<_> = CertificateDer::pem_slice_iter(cert_pem.as_bytes()).collect::<Result<_, _>>().unwrap();
        let key = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(cfg));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        if let Some((u, p)) = user_pass {
            mock.require_auth(u, p);
        }
        let m = Arc::clone(mock);
        tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else { return };
                let (acceptor, m) = (acceptor.clone(), Arc::clone(&m));
                tokio::spawn(async move {
                    if let Ok(tls) = acceptor.accept(tcp).await {
                        m.serve(tls).await;
                    }
                });
            }
        });
        (port, cert_pem)
    }

    fn config(name: &str, port: u16, ca: Option<String>, pass: &str, backup: bool) -> ProviderConfig {
        ProviderConfig {
            name: name.into(),
            host: "localhost".into(),
            port,
            username: "bob".into(),
            password: SecretString::from(pass),
            ca_pem: ca,
            max_connections: 3,
            pipeline_depth: 2,
            backup,
            proxy: None,
            quota: None,
        }
    }

    #[tokio::test]
    async fn the_production_path_logs_in_over_verified_tls_and_fetches() {
        let mock = MockServer::new();
        mock.add_part("a@t", "f", 5, (1, 1), 0, b"hello");
        let (port, ca) = tls_front(&mock, Some(("bob", "hunter2"))).await;
        let (fetcher, errors) =
            build_fetcher(&[config("main", port, Some(ca), "hunter2", false)], FetchConfig::default());
        assert!(errors.is_empty());
        let a = fetcher.article("a@t", Priority::Blocking).await.unwrap();
        assert_eq!(&a.data[..], b"hello");
    }

    #[tokio::test]
    async fn every_connection_goes_through_the_proxy_and_a_dead_one_stops_it() {
        let mock = MockServer::new();
        mock.add_part("a@t", "f", 5, (1, 1), 0, b"hello");
        let (port, ca) = tls_front(&mock, Some(("bob", "hunter2"))).await;
        let (socks, seen) = crate::proxy::tests::socks_proxy(None).await;

        let mut through = config("main", port, Some(ca.clone()), "hunter2", false);
        through.proxy = Some(Arc::new(Endpoint::new(proxy::Scheme::Socks5h, "127.0.0.1", socks, None, None).unwrap()));
        let (fetcher, _) = build_fetcher(&[through], FetchConfig::default());
        assert_eq!(&fetcher.article("a@t", Priority::Blocking).await.unwrap().data[..], b"hello");
        assert!(!seen.lock().unwrap().is_empty(), "it went through the proxy");

        let free = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        let mut dead = config("main", port, Some(ca), "hunter2", false);
        dead.proxy = Some(Arc::new(Endpoint::new(proxy::Scheme::Socks5h, "127.0.0.1", free, None, None).unwrap()));
        let before = mock.stats.accepted.load(std::sync::atomic::Ordering::SeqCst);
        let (fetcher, _) = build_fetcher(&[dead], FetchConfig::default());
        assert!(fetcher.article("a@t", Priority::Blocking).await.is_err());
        assert_eq!(mock.stats.accepted.load(std::sync::atomic::Ordering::SeqCst), before, "no direct connection");
    }

    #[tokio::test]
    async fn a_wrong_password_is_a_refused_login_and_does_not_leak_it() {
        let mock = MockServer::new();
        mock.add_part("a@t", "f", 5, (1, 1), 0, b"hello");
        let (port, ca) = tls_front(&mock, Some(("bob", "right"))).await;
        let (fetcher, _) = build_fetcher(&[config("main", port, Some(ca), "wrong", false)], FetchConfig::default());
        assert!(fetcher.article("a@t", Priority::Blocking).await.is_err());
        let shown = format!("{:?}", config("main", port, None, "wrong", false));
        assert!(!shown.contains("wrong"), "the password is redacted in Debug output: {shown}");
    }

    #[tokio::test]
    async fn an_untrusted_server_is_never_used() {
        let mock = MockServer::new();
        mock.add_part("a@t", "f", 5, (1, 1), 0, b"hello");
        let (port, _ca) = tls_front(&mock, None).await;
        let (fetcher, _) = build_fetcher(&[config("main", port, None, "x", false)], FetchConfig::default());
        assert!(fetcher.article("a@t", Priority::Blocking).await.is_err());
        assert_eq!(mock.stats.bodies.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn backups_come_after_primaries_and_a_bad_ca_only_skips_that_provider() {
        let primary = MockServer::new();
        let backup = MockServer::new();
        backup.add_part("a@t", "f", 5, (1, 1), 0, b"hello");
        let (pp, pca) = tls_front(&primary, None).await;
        let (bp, bca) = tls_front(&backup, None).await;
        let providers = [
            config("backup", bp, Some(bca), "x", true),
            config("broken", 1, Some("not a certificate".into()), "x", false),
            config("main", pp, Some(pca), "x", false),
        ];
        let (fetcher, errors) = build_fetcher(&providers, FetchConfig::default());
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, "broken");
        // The primary has no copy (430); the backup has.
        assert_eq!(&fetcher.article("a@t", Priority::Blocking).await.unwrap().data[..], b"hello");
        assert_eq!(primary.stats.accepted.load(std::sync::atomic::Ordering::SeqCst), 1, "the primary was asked first");
    }
}
