//! One port, https and plain http (docs/specs/indexer-proxy.md §9.4).
//!
//! Radarr and Sonarr reject predatarr's self-signed certificate by default, so the port also
//! answers plain http, but only to peers inside a private-network allow-list, and only for the
//! indexer proxy and the health probe (the `plain_guard` middleware sends a browser's GET/HEAD of
//! a GUI page to https with 307 and refuses everything else with 421). The first byte of each
//! connection tells which one it is: a TLS handshake starts with 0x16.

use std::collections::HashSet;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use axum_server::accept::Accept;
use axum_server::tls_rustls::{RustlsAcceptor, RustlsConfig};
use ipnet::IpNet;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::server::TlsStream;

use crate::config::canonical_ip;

/// How long a new connection may stay silent before it is dropped.
const SNIFF_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a client may take to send a request's head, and an idle keep-alive connection may
/// wait for its next request. The request timeout only starts once the head is in.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(15);
/// HTTP/2 pings an idle connection this often, and drops it when a ping goes unanswered for
/// [`H2_PING_TIMEOUT`].
const H2_PING_EVERY: Duration = Duration::from_secs(30);
const H2_PING_TIMEOUT: Duration = Duration::from_secs(15);

/// Give hyper a timer and time limits. Without a timer hyper skips its header-read timeout, so a
/// client sending a header byte every few seconds held its connection (and task) forever.
pub fn harden(b: &mut hyper_util::server::conn::auto::Builder<hyper_util::rt::TokioExecutor>, header_read: Duration) {
    b.http1().timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(header_read);
    b.http2()
        .timer(hyper_util::rt::TokioTimer::new())
        .keep_alive_interval(H2_PING_EVERY)
        .keep_alive_timeout(H2_PING_TIMEOUT);
}

/// The peers of live plain-http connections. A peer address (ip and port) is unique while its
/// connection lives, so the request layer can ask "did this request arrive in clear?".
#[derive(Default)]
pub struct PlainConns(Mutex<HashSet<SocketAddr>>);

impl PlainConns {
    pub fn contains(&self, peer: &SocketAddr) -> bool {
        self.lock().contains(peer)
    }

    /// How many plain connections are open.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<SocketAddr>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    pub fn insert_for_test(&self, peer: SocketAddr) {
        self.lock().insert(peer);
    }
}

pub struct Registered {
    conns: Arc<PlainConns>,
    peer: SocketAddr,
}

impl Drop for Registered {
    fn drop(&mut self) {
        self.conns.lock().remove(&self.peer);
    }
}

pub enum Conn {
    Tls(Box<TlsStream<TcpStream>>),
    Plain(TcpStream, Registered),
}

impl AsyncRead for Conn {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
            Self::Plain(s, _) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Conn {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
            Self::Plain(s, _) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
            Self::Plain(s, _) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
            Self::Plain(s, _) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

#[derive(Clone)]
pub struct SniffAcceptor {
    tls: RustlsAcceptor,
    /// `None`: plain http is not accepted at all.
    plain: Option<(Arc<Vec<IpNet>>, Arc<PlainConns>)>,
}

impl SniffAcceptor {
    pub fn new(config: RustlsConfig, plain: Option<(Vec<IpNet>, Arc<PlainConns>)>) -> Self {
        Self { tls: RustlsAcceptor::new(config), plain: plain.map(|(n, c)| (Arc::new(n), c)) }
    }
}

/// True if a first byte starts a TLS handshake (record type 22).
pub fn looks_like_tls(first: u8) -> bool {
    first == 0x16
}

pub fn peer_allowed(nets: &[IpNet], peer: &SocketAddr) -> bool {
    let ip = canonical_ip(peer.ip());
    nets.iter().any(|n| n.contains(&ip))
}

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

impl<S: Send + 'static> Accept<TcpStream, S> for SniffAcceptor {
    type Stream = Conn;
    type Service = S;
    type Future = BoxFuture<io::Result<(Conn, S)>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let me = self.clone();
        Box::pin(async move {
            // Off unless asked for (axum-server's acceptors leave it to NoDelayAcceptor). An answer
            // written in two parts could otherwise wait out the client's delayed ACK.
            let _ = stream.set_nodelay(true);
            let mut first = [0u8; 1];
            let n = tokio::time::timeout(SNIFF_TIMEOUT, stream.peek(&mut first))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no data from a new connection"))??;
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed before sending data"));
            }
            if looks_like_tls(first[0]) {
                let (tls, service) = me.tls.accept(stream, service).await?;
                return Ok((Conn::Tls(Box::new(tls)), service));
            }
            let Some((nets, conns)) = me.plain else {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "plain http is off"));
            };
            let peer = stream.peer_addr()?;
            if !peer_allowed(&nets, &peer) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "plain http from outside the allowed networks",
                ));
            }
            conns.lock().insert(peer);
            Ok((Conn::Plain(stream, Registered { conns, peer }), service))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accepted_connections_do_not_wait_for_nagle() {
        crate::tls::install_provider();
        let dir = crate::testutil::tempdir().unwrap();
        let (cert, key) = crate::tls::generate(&["localhost".to_owned()]).unwrap();
        std::fs::write(dir.path().join("c.pem"), cert).unwrap();
        std::fs::write(dir.path().join("k.pem"), key).unwrap();
        let config = crate::tls::load(&dir.path().join("c.pem"), &dir.path().join("k.pem")).await.unwrap();
        let nets = vec!["127.0.0.0/8".parse().unwrap()];
        let acceptor = SniffAcceptor::new(config, Some((nets, Arc::new(PlainConns::default()))));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut client, b"GET").await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let (conn, ()) = Accept::accept(&acceptor, stream, ()).await.unwrap();
        let Conn::Plain(stream, _) = conn else { panic!("sniffed as TLS") };
        assert!(stream.nodelay().unwrap());
    }

    #[test]
    fn a_tls_handshake_starts_with_0x16_and_http_does_not() {
        assert!(looks_like_tls(0x16));
        for b in b"GET POST PUT HEAD DELETE OPTIONS PATCH CONNECT PRI" {
            assert!(!looks_like_tls(*b));
        }
    }

    #[test]
    fn only_private_peers_pass_the_default_networks() {
        let nets: Vec<IpNet> = ["127.0.0.0/8", "::1/128", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"]
            .iter()
            .map(|n| n.parse().unwrap())
            .collect();
        for ok in [
            "127.0.0.1:1",
            "10.1.2.3:5",
            "172.18.0.9:5",
            "192.168.1.1:5",
            "[::1]:5",
            "[fd00::1]:5",
            "[::ffff:10.0.0.1]:5",
        ] {
            assert!(peer_allowed(&nets, &ok.parse().unwrap()), "{ok}");
        }
        for bad in ["8.8.8.8:5", "172.32.0.1:5", "169.254.169.254:5", "[2001:db8::1]:5", "[::ffff:8.8.8.8]:5"] {
            assert!(!peer_allowed(&nets, &bad.parse().unwrap()), "{bad}");
        }
    }

    #[test]
    fn a_connection_is_forgotten_when_it_ends() {
        let conns = Arc::new(PlainConns::default());
        let peer: SocketAddr = "10.0.0.1:4000".parse().unwrap();
        conns.lock().insert(peer);
        assert!(conns.contains(&peer));
        drop(Registered { conns: conns.clone(), peer });
        assert!(!conns.contains(&peer));
    }
}
