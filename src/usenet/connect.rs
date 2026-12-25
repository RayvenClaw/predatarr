//! The only way the application opens an NNTP connection: TCP, then TLS with certificate and host
//! name verification. There is no plain-text path. Trust is the bundled Mozilla root set plus an
//! optional extra CA (PEM) for a private server, never the host's store.

use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};

use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::proxy::{self, DialError, Endpoint, Stream};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Most certificates read from an extra CA file.
const MAX_EXTRA_CERTS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectError {
    #[error("the extra CA is not usable: {0}")]
    BadCa(&'static str),
    #[error("not a valid server name")]
    BadHost,
    #[error("could not connect")]
    Tcp,
    #[error("connect timed out")]
    Timeout,
    #[error(transparent)]
    Proxy(DialError),
    #[error("TLS handshake failed")]
    Tls,
}

impl From<DialError> for ConnectError {
    fn from(e: DialError) -> Self {
        match e {
            DialError::Tcp => Self::Tcp,
            DialError::Timeout => Self::Timeout,
            DialError::BadHost => Self::BadHost,
            other => Self::Proxy(other),
        }
    }
}

/// A client config that verifies the server against the bundled roots plus `extra_ca_pem`.
pub fn tls_config(extra_ca_pem: Option<&[u8]>) -> Result<Arc<rustls::ClientConfig>, ConnectError> {
    let mut roots = rustls::RootCertStore::empty();
    // The same bundled roots as the indexer client (src/arr/client.rs).
    for der in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
        roots.add(der.clone()).map_err(|_| ConnectError::Tls)?;
    }
    if let Some(pem) = extra_ca_pem {
        let mut added = 0usize;
        for cert in CertificateDer::pem_slice_iter(pem) {
            let cert = cert.map_err(|_| ConnectError::BadCa("not PEM"))?;
            added = added.saturating_add(1);
            if added > MAX_EXTRA_CERTS {
                return Err(ConnectError::BadCa("too many certificates"));
            }
            roots.add(cert).map_err(|_| ConnectError::BadCa("not a certificate"))?;
        }
        if added == 0 {
            return Err(ConnectError::BadCa("no certificate found"));
        }
    }
    crate::tls::install_provider();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| ConnectError::Tls)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Opens a verified TLS connection to `host:port`, directly.
pub async fn connect_tls(
    host: &str,
    port: u16,
    config: &Arc<rustls::ClientConfig>,
) -> Result<TlsStream<Stream>, ConnectError> {
    connect_via(None, host, port, config).await
}

/// Opens a verified TLS connection to `host:port`, through `proxy` when given. The certificate
/// check is the same either way: TLS runs inside the tunnel, so the proxy sees only ciphertext.
pub async fn connect_via(
    proxy: Option<&Endpoint>,
    host: &str,
    port: u16,
    config: &Arc<rustls::ClientConfig>,
) -> Result<TlsStream<Stream>, ConnectError> {
    let name = ServerName::try_from(host.to_owned()).map_err(|_| ConnectError::BadHost)?;
    let stream = proxy::dial(proxy, host, port).await.map_err(ConnectError::from)?;
    timeout(CONNECT_TIMEOUT, TlsConnector::from(Arc::clone(config)).connect(name, stream))
        .await
        .map_err(|_| ConnectError::Timeout)?
        .map_err(|_| ConnectError::Tls)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use rustls::pki_types::PrivateKeyDer;
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    use super::*;
    use crate::usenet::client::{Connection, Timeouts};
    use crate::usenet::mock::MockServer;
    use crate::usenet::yenc;

    /// A TLS front for the mock server on 127.0.0.1, with a certificate for `localhost`.
    async fn tls_server() -> (u16, String, Arc<MockServer>) {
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
        let mock = MockServer::new();
        mock.add_part("a@t", "f.bin", 5, (1, 1), 0, b"hello");
        let m = Arc::clone(&mock);
        tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else { return };
                let acceptor = acceptor.clone();
                let m = Arc::clone(&m);
                tokio::spawn(async move {
                    if let Ok(tls) = acceptor.accept(tcp).await {
                        m.serve(tls).await;
                    }
                });
            }
        });
        (port, cert_pem, mock)
    }

    #[tokio::test]
    async fn reads_an_article_over_verified_tls() {
        let (port, ca, _mock) = tls_server().await;
        let config = tls_config(Some(ca.as_bytes())).unwrap();
        let tls = connect_tls("localhost", port, &config).await.unwrap();
        let mut c = Connection::open(tls, None, Timeouts::default()).await.unwrap();
        let body = c.bodies(&["a@t"], 1).await.remove(0).unwrap();
        assert_eq!(yenc::decode(&body).unwrap().data, b"hello");
    }

    #[tokio::test]
    async fn an_untrusted_certificate_is_refused() {
        let (port, _ca, _mock) = tls_server().await;
        let config = tls_config(None).unwrap();
        assert_eq!(connect_tls("localhost", port, &config).await.err(), Some(ConnectError::Tls));
    }

    #[tokio::test]
    async fn a_certificate_for_another_name_is_refused() {
        let (port, ca, _mock) = tls_server().await;
        let config = tls_config(Some(ca.as_bytes())).unwrap();
        // The certificate names `localhost`, not the address.
        assert_eq!(connect_tls("127.0.0.1", port, &config).await.err(), Some(ConnectError::Tls));
    }

    #[tokio::test]
    async fn a_closed_port_and_bad_names_fail_cleanly() {
        let config = tls_config(None).unwrap();
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        assert_eq!(connect_tls("127.0.0.1", free, &config).await.err(), Some(ConnectError::Tcp));
        assert_eq!(connect_tls("bad host!", 563, &config).await.err(), Some(ConnectError::BadHost));
    }

    #[test]
    fn extra_ca_input_is_validated() {
        assert!(matches!(tls_config(Some(b"")), Err(ConnectError::BadCa(_))));
        assert!(matches!(tls_config(Some(b"not pem at all")), Err(ConnectError::BadCa(_))));
        let (cert, _) = crate::tls::generate(&["x.test".to_owned()]).unwrap();
        assert!(tls_config(Some(cert.as_bytes())).is_ok());
        let many = cert.repeat(MAX_EXTRA_CERTS + 1);
        assert_eq!(tls_config(Some(many.as_bytes())).err(), Some(ConnectError::BadCa("too many certificates")));
    }
}
