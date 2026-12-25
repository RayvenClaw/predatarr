//! An in-memory NNTP server for tests (docs/specs/streaming.md §6.3): serves articles over any
//! stream and injects the faults the client, pool and scheduler must survive. Test support only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, duplex};

use super::yenc;

/// What the server does instead of serving an article.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Answer `430`.
    Missing,
    /// Answer with a status the client does not expect.
    WrongCode,
    /// Send this many bytes of the answer, then close the connection.
    CutAfter(usize),
    /// Never answer.
    Stall,
}

#[derive(Default)]
pub struct Stats {
    /// Connections open right now.
    pub open: AtomicUsize,
    /// Most connections open at once.
    pub peak: AtomicUsize,
    /// Connections accepted.
    pub accepted: AtomicUsize,
    /// `BODY` answers sent in full.
    pub bodies: AtomicUsize,
    /// Most command lines that arrived in a single read (shows pipelining).
    pub max_batch: AtomicUsize,
    /// Connections turned away by the connection cap.
    pub refused: AtomicUsize,
    /// Body bytes put on the wire, those of an answer the client walked away from included.
    pub body_bytes: AtomicU64,
}

/// The line to a distant provider, for measurements (`examples/stream_perf.rs`).
#[derive(Debug, Clone, Copy)]
pub struct Line {
    /// Added before every answer.
    pub round_trip: Duration,
    /// Bytes per second one connection gets at most.
    pub per_connection: u64,
    /// Bytes per second all connections share.
    pub shared: u64,
    /// One connection in this many gets a twentieth of its speed (0: none), as happens on real lines.
    pub slow_one_in: usize,
}

/// Bytes of a body sent at a time over a [`Line`].
const LINE_CHUNK: usize = 32 << 10;

#[derive(Default)]
pub struct MockServer {
    articles: Mutex<HashMap<String, Vec<u8>>>,
    faults: Mutex<HashMap<String, Fault>>,
    auth: Mutex<Option<(String, String)>>,
    greeting: AtomicU16,
    /// The next this many `BODY`/`STAT` commands, on any connection, are answered with
    /// `limit_code` and the connection is closed (a provider that throttles).
    limit_left: AtomicUsize,
    limit_code: AtomicU16,
    /// Connections beyond this many open ones are greeted with `502` and closed (0 = no cap).
    conn_cap: AtomicUsize,
    pub stats: Stats,
    /// How long every article body takes, to play a slow provider.
    pub body_delay: Mutex<Duration>,
    /// The simulated line; none: as fast as memory.
    line: Mutex<Option<Line>>,
    /// Told to hang up on every connection that waits for a command.
    hang_up: tokio::sync::Notify,
    /// When the shared part of the line is free again.
    line_free: Mutex<Option<Instant>>,
}

impl MockServer {
    pub fn new() -> Arc<Self> {
        let s = MockServer::default();
        s.greeting.store(200, Ordering::Relaxed);
        Arc::new(s)
    }

    /// Stores the raw (undotted) article body under a message id.
    pub fn add_article(&self, id: &str, body: Vec<u8>) {
        self.articles.lock().unwrap().insert(id.to_owned(), body);
    }

    /// Stores a yEnc part of a file.
    /// `part` is (part number, total parts).
    pub fn add_part(&self, id: &str, name: &str, file_size: u64, part: (u32, u32), begin: u64, data: &[u8]) {
        self.add_article(id, yenc::encode(name, file_size, part.0, Some(part.1), begin, data, 128));
    }

    /// Ends every connection that is waiting for a command, as a server's idle timeout does.
    pub fn close_idle(&self) {
        self.hang_up.notify_waiters();
    }

    /// Puts a simulated line between the server and its clients.
    pub fn set_line(&self, line: Line) {
        *self.line.lock().unwrap() = Some(line);
    }

    /// Sends a body, at the pace of the simulated line if there is one.
    async fn send_body<S: AsyncWrite + Unpin>(&self, io: &mut S, wire: &[u8], nth: usize) -> std::io::Result<()> {
        let Some(line) = *self.line.lock().unwrap() else {
            io.write_all(wire).await?;
            self.stats.body_bytes.fetch_add(wire.len() as u64, Ordering::SeqCst);
            return Ok(());
        };
        let slow = line.slow_one_in > 0 && nth.is_multiple_of(line.slow_one_in);
        let speed = if slow { line.per_connection / 20 } else { line.per_connection };
        let took = |bytes: usize, rate: u64| Duration::from_secs_f64(bytes as f64 / rate.max(1) as f64);
        let mut own = Instant::now();
        for chunk in wire.chunks(LINE_CHUNK) {
            own += took(chunk.len(), speed);
            let turn = {
                let mut free = self.line_free.lock().unwrap();
                let turn = free.unwrap_or(own).max(Instant::now()) + took(chunk.len(), line.shared);
                *free = Some(turn);
                turn
            };
            tokio::time::sleep_until(own.max(turn).into()).await;
            io.write_all(chunk).await?;
            self.stats.body_bytes.fetch_add(chunk.len() as u64, Ordering::SeqCst);
        }
        Ok(())
    }

    pub fn fault(&self, id: &str, f: Fault) {
        self.faults.lock().unwrap().insert(id.to_owned(), f);
    }

    pub fn clear_fault(&self, id: &str) {
        self.faults.lock().unwrap().remove(id);
    }

    pub fn require_auth(&self, user: &str, pass: &str) {
        *self.auth.lock().unwrap() = Some((user.to_owned(), pass.to_owned()));
    }

    pub fn set_greeting(&self, code: u16) {
        self.greeting.store(code, Ordering::Relaxed);
    }

    /// Answers the next `n` `BODY`/`STAT` commands with `code` and closes the connection.
    pub fn limit_next(&self, n: usize, code: u16) {
        self.limit_code.store(code, Ordering::SeqCst);
        self.limit_left.store(n, Ordering::SeqCst);
    }

    /// Turns away every connection beyond `n` open ones with `502 too many connections`.
    pub fn cap_connections(&self, n: usize) {
        self.conn_cap.store(n, Ordering::SeqCst);
    }

    /// A new connection to this server: the returned end is the client's.
    pub fn connect(self: &Arc<Self>) -> DuplexStream {
        let (client, server) = duplex(1 << 20);
        tokio::spawn(Arc::clone(self).serve(server));
        client
    }

    pub async fn serve<S: AsyncRead + AsyncWrite + Unpin>(self: Arc<Self>, mut io: S) {
        struct Open(Arc<MockServer>);
        impl Drop for Open {
            fn drop(&mut self) {
                self.0.stats.open.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let now = self.stats.open.fetch_add(1, Ordering::SeqCst) + 1;
        self.stats.peak.fetch_max(now, Ordering::SeqCst);
        let nth = self.stats.accepted.fetch_add(1, Ordering::SeqCst) + 1;
        let _guard = Open(Arc::clone(&self));

        let cap = self.conn_cap.load(Ordering::SeqCst);
        if cap > 0 && now > cap {
            self.stats.refused.fetch_add(1, Ordering::SeqCst);
            let _ = io.write_all(b"502 too many connections\r\n").await;
            return;
        }
        let code = self.greeting.load(Ordering::Relaxed);
        if io.write_all(format!("{code} mock ready\r\n").as_bytes()).await.is_err() {
            return;
        }
        let required = self.auth.lock().unwrap().clone();
        let mut authed = required.is_none();
        let mut user: Option<String> = None;
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 8192];
        loop {
            let n = tokio::select! {
                read = io.read(&mut tmp) => match read {
                    Ok(0) | Err(_) => return,
                    Ok(n) => n,
                },
                () = self.hang_up.notified() => return,
            };
            buf.extend_from_slice(&tmp[..n]);
            let mut lines = 0usize;
            while let Some(i) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=i).collect();
                lines += 1;
                let text = String::from_utf8_lossy(&line).trim_end().to_owned();
                let reply = self.handle(&text, required.as_ref(), &mut authed, &mut user);
                let round_trip = self.line.lock().unwrap().map(|l| l.round_trip);
                if let Some(t) = round_trip {
                    tokio::time::sleep(t).await;
                }
                match reply {
                    Reply::Line(s) => {
                        if io.write_all(format!("{s}\r\n").as_bytes()).await.is_err() {
                            return;
                        }
                    }
                    Reply::Body(wire) => {
                        let delay = *self.body_delay.lock().unwrap();
                        if !delay.is_zero() {
                            tokio::time::sleep(delay).await;
                        }
                        if self.send_body(&mut io, &wire, nth).await.is_err() {
                            return;
                        }
                        self.stats.bodies.fetch_add(1, Ordering::SeqCst);
                    }
                    Reply::Cut(wire) => {
                        let _ = io.write_all(&wire).await;
                        let _ = io.flush().await;
                        return;
                    }
                    Reply::Stall => std::future::pending::<()>().await,
                    Reply::Close => return,
                }
            }
            self.stats.max_batch.fetch_max(lines, Ordering::SeqCst);
        }
    }

    fn handle(
        &self,
        line: &str,
        required: Option<&(String, String)>,
        authed: &mut bool,
        user: &mut Option<String>,
    ) -> Reply {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        match verb.to_ascii_uppercase().as_str() {
            "AUTHINFO" => {
                let (sub, arg) = rest.split_once(' ').unwrap_or((rest, ""));
                match (sub.to_ascii_uppercase().as_str(), required) {
                    ("USER", Some(_)) => {
                        *user = Some(arg.to_owned());
                        Reply::Line("381 password required".into())
                    }
                    ("PASS", Some((u, p))) => {
                        if user.as_deref() == Some(u.as_str()) && arg == p {
                            *authed = true;
                            Reply::Line("281 welcome".into())
                        } else {
                            Reply::Line("481 authentication failed".into())
                        }
                    }
                    ("USER", None) => Reply::Line("281 no login needed".into()),
                    _ => Reply::Line("501 syntax".into()),
                }
            }
            "BODY" | "STAT" => {
                if !*authed {
                    return Reply::Line("480 authentication required".into());
                }
                let limited = self.limit_left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
                if limited.is_ok() {
                    let code = self.limit_code.load(Ordering::SeqCst);
                    return Reply::Cut(format!("{code} too many connections\r\n").into_bytes());
                }
                let id = rest.trim().trim_start_matches('<').trim_end_matches('>');
                let fault = self.faults.lock().unwrap().get(id).copied();
                let body = self.articles.lock().unwrap().get(id).cloned();
                let is_body = verb.eq_ignore_ascii_case("BODY");
                match (fault, body) {
                    (Some(Fault::Missing), _) | (None, None) => Reply::Line(format!("430 no such article <{id}>")),
                    (Some(Fault::WrongCode), _) => Reply::Line("500 boom".into()),
                    (Some(Fault::Stall), _) => Reply::Stall,
                    (Some(Fault::CutAfter(n)), Some(b)) => {
                        let mut wire = wire_body(id, &b);
                        wire.truncate(n);
                        Reply::Cut(wire)
                    }
                    (Some(Fault::CutAfter(_)), None) => Reply::Close,
                    (None, Some(b)) if is_body => Reply::Body(wire_body(id, &b)),
                    (None, Some(_)) => Reply::Line(format!("223 0 <{id}>")),
                }
            }
            "DATE" => Reply::Line("111 20260101000000".into()),
            "QUIT" => Reply::Close,
            _ => Reply::Line("500 unknown command".into()),
        }
    }
}

enum Reply {
    Line(String),
    Body(Vec<u8>),
    Cut(Vec<u8>),
    Stall,
    Close,
}

/// `222` status, the dot-stuffed body and the terminator.
fn wire_body(id: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!("222 0 <{id}> body follows\r\n").into_bytes();
    for line in body.split_inclusive(|&b| b == b'\n') {
        if line.first() == Some(&b'.') {
            out.push(b'.');
        }
        out.extend_from_slice(line);
    }
    if !out.ends_with(b"\n") {
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    out
}

/// A [`Dialer`](super::pool::Dialer) that connects to a [`MockServer`], for pool and fetcher tests.
pub struct MockDialer {
    pub server: Arc<MockServer>,
    pub auth: Option<(String, String)>,
    pub timeouts: super::client::Timeouts,
    /// While set, dialing fails with an I/O error.
    pub fail: std::sync::atomic::AtomicBool,
    /// Time every dial takes.
    pub delay: Mutex<std::time::Duration>,
}

impl MockDialer {
    pub fn new(server: &Arc<MockServer>) -> Self {
        MockDialer {
            server: Arc::clone(server),
            auth: None,
            timeouts: super::client::Timeouts {
                status: std::time::Duration::from_millis(300),
                stall: std::time::Duration::from_millis(300),
            },
            fail: std::sync::atomic::AtomicBool::new(false),
            delay: Mutex::new(std::time::Duration::ZERO),
        }
    }
}

impl super::pool::Dialer for MockDialer {
    type Stream = DuplexStream;

    async fn dial(&self) -> Result<super::client::Connection<DuplexStream>, super::client::ClientError> {
        let delay = *self.delay.lock().unwrap();
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err(super::client::ClientError::Io(std::io::ErrorKind::ConnectionRefused));
        }
        let auth = self.auth.as_ref().map(|(u, p)| (u.as_str(), p.as_str()));
        super::client::Connection::open(self.server.connect(), auth, self.timeouts).await
    }
}

/// Serves `mock` over TLS on 127.0.0.1 with a certificate for `localhost`. Returns the port and
/// the certificate (PEM), which a client trusts as its extra CA. Test support.
pub async fn serve_tls(mock: &Arc<MockServer>) -> (u16, String) {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};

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
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mock = Arc::clone(mock);
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else { return };
            let acceptor = acceptor.clone();
            let mock = Arc::clone(&mock);
            tokio::spawn(async move {
                if let Ok(tls) = acceptor.accept(tcp).await {
                    mock.serve(tls).await;
                }
            });
        }
    });
    (port, cert_pem)
}
