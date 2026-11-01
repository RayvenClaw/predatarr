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

use axum::Router;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use ipnet::IpNet;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tower::ServiceExt;

use crate::config::canonical_ip;

/// How long a new connection may stay silent before it is dropped.
const SNIFF_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a TLS handshake may take once it has started.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Open connections at most. The next one waits in the kernel's queue, so a flood of idle sockets
/// cannot use up the process's file descriptors.
const MAX_CONNECTIONS: usize = 16_384;
/// The pause after a failed accept: running out of file descriptors must not become a busy loop.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

/// How long a client may take to send a request's head, and an idle keep-alive connection may
/// wait for its next request. The request timeout only starts once the head is in.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(15);
/// HTTP/2 pings an idle connection this often, and drops it when a ping goes unanswered for
/// [`H2_PING_TIMEOUT`].
const H2_PING_EVERY: Duration = Duration::from_secs(30);
const H2_PING_TIMEOUT: Duration = Duration::from_secs(15);

/// Give hyper a timer and time limits. Without a timer hyper skips its header-read timeout, so a
/// client sending a header byte every few seconds held its connection (and task) forever.
fn harden(b: &mut Builder<TokioExecutor>, header_read: Duration) {
    b.http1().timer(TokioTimer::new()).header_read_timeout(header_read);
    b.http2().timer(TokioTimer::new()).keep_alive_interval(H2_PING_EVERY).keep_alive_timeout(H2_PING_TIMEOUT);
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
    /// `None`: a server without TLS, where every connection is plain and none of them special.
    Plain(TcpStream, Option<Registered>),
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
    tls: TlsAcceptor,
    handshake: Duration,
    /// `None`: plain http is not accepted at all.
    plain: Option<(Arc<Vec<IpNet>>, Arc<PlainConns>)>,
}

impl SniffAcceptor {
    pub fn new(config: Arc<rustls::ServerConfig>, plain: Option<(Vec<IpNet>, Arc<PlainConns>)>) -> Self {
        let plain = plain.map(|(nets, conns)| (Arc::new(nets), conns));
        Self { tls: TlsAcceptor::from(config), handshake: HANDSHAKE_TIMEOUT, plain }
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

impl SniffAcceptor {
    /// Tells TLS from plain http and takes the connection through the handshake. An error means
    /// the connection is dropped.
    pub async fn accept(&self, stream: TcpStream) -> io::Result<Conn> {
        // An answer written in two parts could otherwise wait out the client's delayed ACK.
        let _ = stream.set_nodelay(true);
        let mut first = [0u8; 1];
        let n = tokio::time::timeout(SNIFF_TIMEOUT, stream.peek(&mut first))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no data from a new connection"))??;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed before sending data"));
        }
        if looks_like_tls(first[0]) {
            let tls = tokio::time::timeout(self.handshake, self.tls.accept(stream))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "TLS handshake timed out"))??;
            return Ok(Conn::Tls(Box::new(tls)));
        }
        let Some((nets, conns)) = &self.plain else {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "plain http is off"));
        };
        let peer = stream.peer_addr()?;
        if !peer_allowed(nets, &peer) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "plain http from outside the allowed networks",
            ));
        }
        conns.lock().insert(peer);
        Ok(Conn::Plain(stream, Some(Registered { conns: conns.clone(), peer })))
    }
}

/// How the server runs: limits that tests shorten.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub header_read: Duration,
    /// How long connections may finish after a stop before they are cut.
    pub drain: Duration,
    pub connections: usize,
}

impl Limits {
    pub fn new(drain: Duration) -> Self {
        Self { header_read: HEADER_READ_TIMEOUT, drain, connections: MAX_CONNECTIONS }
    }
}

/// The next connection, once one of `limit`'s places is free.
async fn next_connection(
    listener: &TcpListener,
    limit: &Arc<Semaphore>,
) -> (TcpStream, SocketAddr, OwnedSemaphorePermit) {
    let place = limit.clone().acquire_owned().await.expect("the semaphore is never closed");
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => return (stream, peer, place),
            Err(e) => {
                tracing::debug!(error = %e, "accepting a connection failed");
                tokio::time::sleep(ACCEPT_RETRY).await;
            }
        }
    }
}

/// Serves `app` on `listener` until `stop` completes: https and plain http through `acceptor`, or
/// plain http alone without one. After a stop no new connection is taken, those open finish what
/// they are doing, and whatever still runs after `limits.drain` is cut.
///
/// Every connection has its own task, so a slow handshake holds up nothing else and a panic ends
/// only its connection.
pub async fn serve(
    listener: TcpListener,
    acceptor: Option<SniffAcceptor>,
    app: Router,
    limits: Limits,
    stop: impl Future<Output = ()>,
) {
    let service = app.into_make_service_with_connect_info::<SocketAddr>();
    let mut http = Builder::new(TokioExecutor::new());
    harden(&mut http, limits.header_read);
    let http = Arc::new(http);
    let limit = Arc::new(Semaphore::new(limits.connections));
    let (stopping, stopped) = watch::channel(false);
    let mut connections = JoinSet::new();
    tokio::pin!(stop);

    loop {
        let (stream, peer, place) = tokio::select! {
            biased;
            () = &mut stop => break,
            Some(_) = connections.join_next() => continue,
            next = next_connection(&listener, &limit) => next,
        };
        let (acceptor, http, service, mut stopped) = (acceptor.clone(), http.clone(), service.clone(), stopped.clone());
        connections.spawn(async move {
            let _place = place;
            let accepted = async {
                match &acceptor {
                    Some(acceptor) => acceptor.accept(stream).await,
                    None => {
                        let _ = stream.set_nodelay(true);
                        Ok(Conn::Plain(stream, None))
                    }
                }
            };
            let conn = tokio::select! {
                biased;
                _ = stopped.changed() => return,
                conn = accepted => conn,
            };
            let Ok(conn) = conn else { return };
            let Ok(service) = service.oneshot(peer).await;
            let conn = http.serve_connection_with_upgrades(TokioIo::new(conn), TowerToHyperService::new(service));
            tokio::pin!(conn);
            tokio::select! {
                biased;
                _ = stopped.changed() => {
                    conn.as_mut().graceful_shutdown();
                    let _ = conn.await;
                }
                _ = conn.as_mut() => {}
            }
        });
    }

    // New connections are refused from here on rather than left hanging in the queue.
    drop(listener);
    let _ = stopping.send(true);
    let finished = async { while connections.join_next().await.is_some() {} };
    if tokio::time::timeout(limits.drain, finished).await.is_err() {
        connections.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn acceptor(dir: &std::path::Path) -> SniffAcceptor {
        let (cert, key) = crate::tls::generate(&["localhost".to_owned()]).unwrap();
        std::fs::write(dir.join("c.pem"), cert).unwrap();
        std::fs::write(dir.join("k.pem"), key).unwrap();
        let config = crate::tls::load(&dir.join("c.pem"), &dir.join("k.pem")).await.unwrap();
        let nets = vec!["127.0.0.0/8".parse().unwrap()];
        SniffAcceptor::new(config, Some((nets, Arc::new(PlainConns::default()))))
    }

    #[tokio::test]
    async fn a_stalled_handshake_is_given_up() {
        let dir = crate::testutil::tempdir().unwrap();
        let mut acceptor = acceptor(dir.path()).await;
        acceptor.handshake = Duration::from_millis(50);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut client, &[0x16]).await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let Err(e) = acceptor.accept(stream).await else { panic!("a handshake that never ended") };
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn accepted_connections_do_not_wait_for_nagle() {
        let dir = crate::testutil::tempdir().unwrap();
        let acceptor = acceptor(dir.path()).await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut client, b"GET").await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let conn = acceptor.accept(stream).await.unwrap();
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
