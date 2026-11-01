//! The server's lifetime on a real socket: what a stop does to running requests, and what a client
//! can and cannot do to the accept loop.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::ConnectInfo;
use axum::routing::get;
use ipnet::IpNet;
use predatarr::listener::{Limits, PlainConns, SniffAcceptor, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;

const SHORT: Duration = Duration::from_millis(100);
/// Long enough that a test ending sooner did not wait it out.
const LONG: Duration = Duration::from_secs(30);

async fn panics() -> &'static str {
    panic!("in a handler")
}

fn app() -> Router {
    Router::new()
        .route("/fast", get(|| async { "fast" }))
        .route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                "slow"
            }),
        )
        .route("/stuck", get(std::future::pending::<&str>))
        .route("/panic", get(panics))
        .route("/peer", get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { peer.to_string() }))
}

struct Server {
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    done: JoinHandle<()>,
}

impl Server {
    /// Asks it to stop and returns how long that took.
    async fn stopped(self) -> Duration {
        let started = Instant::now();
        self.stop.send(()).unwrap();
        tokio::time::timeout(LONG, self.done).await.expect("the server never ended").unwrap();
        started.elapsed()
    }
}

fn limits(drain: Duration, connections: usize) -> Limits {
    Limits { header_read: LONG, drain, connections, per_peer: connections, max_age: LONG }
}

async fn start(acceptor: Option<SniffAcceptor>, limits: Limits) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopping) = oneshot::channel();
    let done = tokio::spawn(serve(listener, acceptor, app(), limits, async {
        let _ = stopping.await;
    }));
    Server { addr, stop, done }
}

fn tls_acceptor() -> SniffAcceptor {
    let (cert, key) = predatarr::tls::generate(&["localhost".to_owned()]).unwrap();
    let config = predatarr::tls::from_pem(cert.as_bytes(), key.as_bytes()).unwrap();
    let nets: Vec<IpNet> = vec!["127.0.0.0/8".parse().unwrap()];
    SniffAcceptor::new(config, Some((nets, Arc::new(PlainConns::default()))))
}

/// A request on an open connection; the connection stays open.
async fn ask(conn: &mut TcpStream, path: &str) -> String {
    conn.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let mut chunk = [0; 1024];
    while !answer.windows(4).any(|w| w == b"\r\n\r\n") || !answer_complete(&answer) {
        let n = conn.read(&mut chunk).await.unwrap();
        if n == 0 {
            break;
        }
        answer.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8_lossy(&answer).into_owned()
}

fn answer_complete(answer: &[u8]) -> bool {
    let text = String::from_utf8_lossy(answer);
    let Some((head, body)) = text.split_once("\r\n\r\n") else { return false };
    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ")?.parse().ok());
    length.is_none_or(|len: usize| body.len() >= len)
}

async fn get_once(addr: SocketAddr, path: &str) -> String {
    ask(&mut TcpStream::connect(addr).await.unwrap(), path).await
}

/// Waits for the end of a connection; true when the peer closed or reset it.
async fn closes(conn: &mut TcpStream) -> bool {
    let mut rest = Vec::new();
    tokio::time::timeout(LONG, conn.read_to_end(&mut rest)).await.is_ok()
}

#[tokio::test]
async fn a_stop_lets_a_running_request_finish() {
    let server = start(None, limits(LONG, 16)).await;
    let addr = server.addr;
    let running = tokio::spawn(get_once(addr, "/slow"));
    tokio::time::sleep(SHORT).await;
    let took = server.stopped().await;
    assert!(running.await.unwrap().ends_with("slow"));
    assert!(took < LONG / 2, "the drain ended with the last request: {took:?}");
    assert!(TcpStream::connect(addr).await.is_err(), "the port is closed after a stop");
}

#[tokio::test]
async fn a_stop_cuts_what_does_not_finish() {
    let server = start(None, limits(SHORT, 16)).await;
    let mut conn = TcpStream::connect(server.addr).await.unwrap();
    conn.write_all(b"GET /stuck HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
    tokio::time::sleep(SHORT).await;
    assert!(server.stopped().await < LONG / 2);
    assert!(closes(&mut conn).await);
}

#[tokio::test]
async fn an_idle_connection_does_not_hold_up_a_stop() {
    let server = start(None, limits(LONG, 16)).await;
    let mut conn = TcpStream::connect(server.addr).await.unwrap();
    assert!(ask(&mut conn, "/fast").await.ends_with("fast"));
    assert!(server.stopped().await < LONG / 2);
    assert!(closes(&mut conn).await);
}

#[tokio::test]
async fn a_client_that_never_speaks_does_not_hold_up_a_stop() {
    let server = start(Some(tls_acceptor()), limits(LONG, 16)).await;
    let silent = TcpStream::connect(server.addr).await.unwrap();
    tokio::time::sleep(SHORT).await;
    assert!(server.stopped().await < LONG / 2);
    drop(silent);
}

#[tokio::test]
async fn a_panic_ends_only_its_connection() {
    let server = start(None, limits(SHORT, 16)).await;
    let mut victim = TcpStream::connect(server.addr).await.unwrap();
    victim.write_all(b"GET /panic HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
    assert!(closes(&mut victim).await);
    assert!(get_once(server.addr, "/fast").await.ends_with("fast"));
    server.stopped().await;
}

#[tokio::test]
async fn a_handler_sees_the_peer_of_its_connection() {
    let server = start(Some(tls_acceptor()), limits(SHORT, 16)).await;
    let mut conn = TcpStream::connect(server.addr).await.unwrap();
    let local = conn.local_addr().unwrap();
    assert!(ask(&mut conn, "/peer").await.ends_with(&local.to_string()));
    server.stopped().await;
}

#[tokio::test]
async fn clients_past_the_limit_wait_their_turn() {
    let server = start(None, limits(SHORT, 1)).await;
    let mut first = TcpStream::connect(server.addr).await.unwrap();
    assert!(ask(&mut first, "/fast").await.ends_with("fast"));

    let mut second = TcpStream::connect(server.addr).await.unwrap();
    second.write_all(b"GET /fast HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
    let mut chunk = [0; 16];
    assert!(tokio::time::timeout(SHORT, second.read(&mut chunk)).await.is_err(), "no place is free yet");

    drop(first);
    let n = tokio::time::timeout(LONG, second.read(&mut chunk)).await.unwrap().unwrap();
    assert!(chunk[..n].starts_with(b"HTTP/1.1 200"));
    server.stopped().await;
}

#[tokio::test]
async fn bad_clients_do_not_stop_the_accept_loop() {
    let server = start(Some(tls_acceptor()), limits(SHORT, 16)).await;
    for hello in [&[0x16, 0xff, 0xff, 0xff, 0xff][..], b"\x00\x01\x02", b"\x16"] {
        let mut conn = TcpStream::connect(server.addr).await.unwrap();
        conn.write_all(hello).await.unwrap();
    }
    drop(TcpStream::connect(server.addr).await.unwrap());
    assert!(get_once(server.addr, "/fast").await.ends_with("fast"));
    server.stopped().await;
}

/// A TLS client that offers `protocols` and accepts any certificate.
async fn tls_client(addr: SocketAddr, protocols: &[&[u8]]) -> tokio_rustls::client::TlsStream<TcpStream> {
    let mut config = (*predatarr::tls::loopback_probe_config()).clone();
    config.alpn_protocols = protocols.iter().map(|p| p.to_vec()).collect();
    let name = "localhost".try_into().unwrap();
    let tcp = TcpStream::connect(addr).await.unwrap();
    TlsConnector::from(Arc::new(config)).connect(name, tcp).await.unwrap()
}

#[tokio::test]
async fn tls_clients_get_http2_when_they_offer_it() {
    let server = start(Some(tls_acceptor()), limits(SHORT, 16)).await;
    let mut h2 = tls_client(server.addr, &[b"h2", b"http/1.1"]).await;
    assert_eq!(h2.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
    // The client's preface and an empty SETTINGS frame; a server speaking HTTP/2 answers with its own.
    h2.write_all(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\x00\x00\x00\x04\x00\x00\x00\x00\x00").await.unwrap();
    let mut frame = [0; 9];
    tokio::time::timeout(LONG, h2.read_exact(&mut frame)).await.unwrap().unwrap();
    assert_eq!(frame[3], 4, "a SETTINGS frame");

    let mut h1 = tls_client(server.addr, &[b"http/1.1"]).await;
    assert_eq!(h1.get_ref().1.alpn_protocol(), Some(&b"http/1.1"[..]));
    h1.write_all(b"GET /fast HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
    let mut answer = [0; 15];
    tokio::time::timeout(LONG, h1.read_exact(&mut answer)).await.unwrap().unwrap();
    assert_eq!(&answer, b"HTTP/1.1 200 OK");
    server.stopped().await;
}
