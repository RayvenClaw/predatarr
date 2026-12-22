//! One NNTP connection: greeting, login and pipelined `BODY`/`STAT`. Generic over the byte stream
//! so tests run it against the mock server; the application only builds it over TLS (`tls` module).
//!
//! A connection that hit an I/O error, a timeout or an unexpected answer is `broken` and must be
//! dropped; a `430` leaves it usable.

use std::io::ErrorKind;
use std::time::Duration;

use bytes::{Buf, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

use super::nntp::{
    DATE_COMMAND, Fed, Kind, MAX_STATUS_LINE, MultiLine, NntpError, QUIT_COMMAND, Status, authinfo_pass_command,
    authinfo_user_command, body_command, parse_status, stat_command,
};

/// Largest article body kept (unstuffed). It sits above what an NZB may declare for one article and
/// what yEnc may decode from one part (16 MiB each) plus yEnc's line and escape overhead, so any
/// article the NZB accepted fits. Posters do use ~4.3 MB articles; an earlier 4 MiB cap refused
/// every one of them.
pub const MAX_BODY: usize = 20 << 20;
const _: () = assert!(MAX_BODY as u64 > super::nzb::MAX_SEGMENT_BYTES + (1 << 20));
/// Most `BODY` commands in flight on one connection.
pub const MAX_PIPELINE: usize = 4;
const READ_CHUNK: usize = 64 * 1024;

/// A whole article body must arrive within this, however steadily the bytes trickle in.
const BODY_DEADLINE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// Longest wait for a status line.
    pub status: Duration,
    /// Longest silence while a body or a write is in progress.
    pub stall: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts { status: Duration::from_secs(15), stall: Duration::from_secs(15) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    #[error("i/o error: {0:?}")]
    Io(ErrorKind),
    #[error("timed out")]
    Timeout,
    #[error("protocol error: {0}")]
    Protocol(&'static str),
    #[error("login refused")]
    Auth,
    #[error("server not ready (status {0})")]
    Unavailable(u16),
    /// The server turned the connection away or cut it off with a "try later" status: a connection
    /// limit, a rate limit, a restart (400/502/503). Worth waiting out, unlike a refused login.
    #[error("server is busy or limiting connections (status {0})")]
    Busy(u16),
}

/// Why one article did not arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ArticleError {
    /// The provider answered `430`, or the id could not be sent.
    #[error("article not found")]
    NotFound,
    /// The connection failed before or while the article arrived.
    #[error("connection failed")]
    Connection,
    /// The provider answered with a "try later" status instead of the article.
    #[error("provider is busy or limiting connections")]
    Busy,
    /// The body was larger than [`MAX_BODY`]: it was read and dropped, the connection is fine.
    #[error("article is too large")]
    TooLarge,
}

pub struct Connection<S> {
    io: S,
    inbuf: BytesMut,
    broken: bool,
    /// What broke the connection, once it is broken.
    cause: Option<ClientError>,
    /// An operation is in progress. If the future is dropped mid-way this stays set, because the
    /// stream then holds an unanswered command or half a body.
    busy: bool,
    t: Timeouts,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    /// Reads the greeting and, with `auth` = (user, password), logs in.
    pub async fn open(io: S, auth: Option<(&str, &str)>, t: Timeouts) -> Result<Self, ClientError> {
        let mut c = Connection { io, inbuf: BytesMut::new(), broken: false, cause: None, busy: false, t };
        c.handshake(auth).await?;
        Ok(c)
    }

    /// What broke the connection, for the pool's diagnostics (never carries credentials).
    pub fn cause(&self) -> Option<&ClientError> {
        self.cause.as_ref()
    }

    /// Whether the connection must be dropped: it failed, or an operation on it never finished.
    pub fn is_broken(&self) -> bool {
        self.broken || self.busy
    }

    /// Whether the server ended the connection, or said anything, while nobody was asking: a "400 idle
    /// timeout", or just the end of the stream. Looks at what has arrived and never waits.
    pub fn has_gone(&mut self) -> bool {
        let mut buf = [0u8; 1];
        let mut buf = tokio::io::ReadBuf::new(&mut buf);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        !self.inbuf.is_empty() || std::pin::Pin::new(&mut self.io).poll_read(&mut cx, &mut buf).is_ready()
    }

    /// Whether an operation was left unfinished (its future was dropped).
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    async fn handshake(&mut self, auth: Option<(&str, &str)>) -> Result<(), ClientError> {
        let greeting = self.read_status(self.t.status).await?;
        match greeting.kind() {
            Kind::Ready => {}
            Kind::Busy => return Err(ClientError::Busy(greeting.code)),
            _ => return Err(ClientError::Unavailable(greeting.code)),
        }
        let Some((user, pass)) = auth else { return Ok(()) };
        self.write(&authinfo_user_command(user).map_err(|_| ClientError::Auth)?).await?;
        let answer = self.read_status(self.t.status).await?;
        match answer.kind() {
            Kind::Authenticated => return Ok(()),
            Kind::PasswordRequired => {}
            Kind::Denied => return Err(ClientError::Auth),
            Kind::Busy => return Err(ClientError::Busy(answer.code)),
            _ => return Err(ClientError::Protocol("unexpected answer to AUTHINFO USER")),
        }
        self.write(&authinfo_pass_command(pass).map_err(|_| ClientError::Auth)?).await?;
        let answer = self.read_status(self.t.status).await?;
        match answer.kind() {
            Kind::Authenticated => Ok(()),
            Kind::Denied => Err(ClientError::Auth),
            Kind::Busy => Err(ClientError::Busy(answer.code)),
            _ => Err(ClientError::Protocol("unexpected answer to AUTHINFO PASS")),
        }
    }

    /// Fetches the bodies of `ids` with up to `depth` commands in flight. One result per id, in
    /// order. The raw body is dot-unstuffed yEnc text; decoding is the caller's job.
    pub async fn bodies(&mut self, ids: &[&str], depth: usize) -> Vec<Result<Vec<u8>, ArticleError>> {
        let depth = depth.clamp(1, MAX_PIPELINE);
        if self.busy {
            return ids.iter().map(|_| Err(ArticleError::Connection)).collect();
        }
        let mut out: Vec<Result<Vec<u8>, ArticleError>> = ids.iter().map(|_| Err(ArticleError::NotFound)).collect();
        // An id that cannot be written as a command is not sent; it stays NotFound.
        let mut sendable: Vec<(usize, Vec<u8>)> = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            if let Ok(cmd) = body_command(id) {
                sendable.push((i, cmd));
            }
        }
        if self.broken {
            for (i, _) in &sendable {
                if let Some(slot) = out.get_mut(*i) {
                    *slot = Err(ArticleError::Connection);
                }
            }
            return out;
        }
        let mut sent = 0usize;
        let mut received = 0usize;
        self.busy = true;
        while received < sendable.len() {
            let mut batch = Vec::new();
            while sent < sendable.len() && sent.saturating_sub(received) < depth {
                if let Some((_, cmd)) = sendable.get(sent) {
                    batch.extend_from_slice(cmd);
                }
                sent = sent.saturating_add(1);
            }
            let step = match self.write(&batch).await {
                Ok(()) => self.read_answer().await,
                Err(e) => Err(e),
            };
            match step {
                Ok(answer) => {
                    if let Some((i, _)) = sendable.get(received)
                        && let Some(slot) = out.get_mut(*i)
                    {
                        *slot = answer;
                    }
                    received = received.saturating_add(1);
                }
                Err(e) => {
                    let lost = match self.fail::<()>(e) {
                        Err(ClientError::Busy(_)) => ArticleError::Busy,
                        _ => ArticleError::Connection,
                    };
                    for (i, _) in sendable.iter().skip(received) {
                        if let Some(slot) = out.get_mut(*i) {
                            *slot = Err(lost);
                        }
                    }
                    break;
                }
            }
        }
        self.busy = false;
        out
    }

    /// Whether the provider has the article (`STAT`).
    pub async fn stat(&mut self, id: &str) -> Result<bool, ClientError> {
        let cmd = stat_command(id).map_err(|_| ClientError::Protocol("message id"))?;
        let status = self.exchange(&cmd).await?;
        match status.kind() {
            Kind::Found => Ok(true),
            Kind::NoSuchArticle => Ok(false),
            Kind::Busy => self.fail(ClientError::Busy(status.code)),
            _ => self.fail(ClientError::Protocol("unexpected answer to STAT")),
        }
    }

    /// `DATE`: a cheap round trip that keeps the connection alive and measures latency.
    pub async fn date(&mut self) -> Result<(), ClientError> {
        let status = self.exchange(DATE_COMMAND).await?;
        if status.kind() == Kind::Date { Ok(()) } else { self.fail(ClientError::Protocol("unexpected answer to DATE")) }
    }

    /// Says goodbye; errors are ignored, the connection is going away anyway.
    pub async fn quit(mut self) {
        let _ = self.write(QUIT_COMMAND).await;
    }

    async fn exchange(&mut self, cmd: &[u8]) -> Result<Status, ClientError> {
        if self.broken || self.busy {
            return Err(ClientError::Protocol("connection is broken"));
        }
        self.busy = true;
        let r = async {
            self.write(cmd).await?;
            self.read_status(self.t.status).await
        }
        .await;
        self.busy = false;
        r.or_else(|e| self.fail(e))
    }

    fn fail<T>(&mut self, e: ClientError) -> Result<T, ClientError> {
        self.broken = true;
        self.cause = Some(e.clone());
        Err(e)
    }

    /// The answer to one `BODY`: the body, `430`, or a connection-level error.
    async fn read_answer(&mut self) -> Result<Result<Vec<u8>, ArticleError>, ClientError> {
        let status = self.read_status(self.t.status).await?;
        match status.kind() {
            Kind::BodyFollows => self.read_body().await,
            Kind::NoSuchArticle => Ok(Err(ArticleError::NotFound)),
            Kind::Busy => Err(ClientError::Busy(status.code)),
            _ => Err(ClientError::Protocol("unexpected answer to BODY")),
        }
    }

    async fn write(&mut self, data: &[u8]) -> Result<(), ClientError> {
        let sent = async {
            self.io.write_all(data).await?;
            self.io.flush().await
        };
        timeout(self.t.stall, sent).await.map_err(|_| ClientError::Timeout)?.map_err(|e| ClientError::Io(e.kind()))
    }

    async fn fill(&mut self, wait: Duration) -> Result<(), ClientError> {
        self.inbuf.reserve(READ_CHUNK);
        let n = timeout(wait, self.io.read_buf(&mut self.inbuf))
            .await
            .map_err(|_| ClientError::Timeout)?
            .map_err(|e| ClientError::Io(e.kind()))?;
        if n == 0 { Err(ClientError::Io(ErrorKind::UnexpectedEof)) } else { Ok(()) }
    }

    async fn read_status(&mut self, wait: Duration) -> Result<Status, ClientError> {
        loop {
            if let Some(i) = self.inbuf.iter().position(|&b| b == b'\n') {
                let line = self.inbuf.split_to(i.saturating_add(1));
                return parse_status(&line).map_err(|_| ClientError::Protocol("status line"));
            }
            if self.inbuf.len() > MAX_STATUS_LINE {
                return Err(ClientError::Protocol("status line too long"));
            }
            self.fill(wait).await?;
        }
    }

    /// One article body; one over [`MAX_BODY`] is read to its end and reported as
    /// [`ArticleError::TooLarge`], leaving the connection usable.
    async fn read_body(&mut self) -> Result<Result<Vec<u8>, ArticleError>, ClientError> {
        let mut body = MultiLine::new(MAX_BODY);
        let started = tokio::time::Instant::now();
        let deadline = started.checked_add(BODY_DEADLINE).unwrap_or(started);
        loop {
            if !self.inbuf.is_empty() {
                let fed = body.feed(&self.inbuf).map_err(|e| match e {
                    NntpError::TooLarge(_) => ClientError::Protocol("article body has no end"),
                    _ => ClientError::Protocol("malformed article body terminator"),
                })?;
                match fed {
                    Fed::Done(used) => {
                        self.inbuf.advance(used.min(self.inbuf.len()));
                        if body.overflowed() {
                            return Ok(Err(ArticleError::TooLarge));
                        }
                        return Ok(Ok(body.into_body()));
                    }
                    Fed::More => self.inbuf.clear(),
                }
            }
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return Err(ClientError::Timeout);
            }
            self.fill(self.t.stall.min(left)).await?;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::usenet::mock::{Fault, MockServer};
    use crate::usenet::yenc;

    const FAST: Timeouts = Timeouts { status: Duration::from_millis(300), stall: Duration::from_millis(300) };

    fn data(n: usize, seed: u8) -> Vec<u8> {
        (0..n).map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed)).collect()
    }

    fn server_with(n: usize) -> (std::sync::Arc<MockServer>, Vec<Vec<u8>>) {
        let s = MockServer::new();
        let parts: Vec<Vec<u8>> = (0..n).map(|i| data(3000 + i, i as u8)).collect();
        for (i, p) in parts.iter().enumerate() {
            s.add_part(&format!("m{i}@t"), "f.bin", 1_000_000, (i as u32 + 1, n as u32), 0, p);
        }
        (s, parts)
    }

    #[tokio::test]
    async fn fetches_and_decodes_bodies_in_order() {
        let (s, parts) = server_with(6);
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        let ids: Vec<String> = (0..6).map(|i| format!("m{i}@t")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let got = c.bodies(&refs, 3).await;
        assert_eq!(got.len(), 6);
        for (g, want) in got.into_iter().zip(&parts) {
            assert_eq!(&yenc::decode(&g.unwrap()).unwrap().data, want);
        }
        assert!(!c.is_broken());
        assert!(s.stats.max_batch.load(Ordering::SeqCst) >= 3, "commands were pipelined");
    }

    #[tokio::test]
    async fn depth_one_does_not_pipeline() {
        let (s, _) = server_with(4);
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        let got = c.bodies(&["m0@t", "m1@t", "m2@t", "m3@t"], 1).await;
        assert!(got.iter().all(Result::is_ok));
        assert_eq!(s.stats.max_batch.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_missing_article_leaves_the_connection_usable() {
        let (s, _) = server_with(3);
        s.fault("m1@t", Fault::Missing);
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        let got = c.bodies(&["m0@t", "m1@t", "m2@t", "nope@t"], 4).await;
        assert!(got[0].is_ok() && got[2].is_ok());
        assert_eq!(got[1], Err(ArticleError::NotFound));
        assert_eq!(got[3], Err(ArticleError::NotFound));
        assert!(!c.is_broken());
        assert!(c.bodies(&["m0@t"], 1).await[0].is_ok());
    }

    #[tokio::test]
    async fn a_dropped_connection_fails_the_rest_and_breaks_it() {
        let (s, _) = server_with(4);
        s.fault("m1@t", Fault::CutAfter(40));
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        let got = c.bodies(&["m0@t", "m1@t", "m2@t", "m3@t"], 4).await;
        assert!(got[0].is_ok());
        assert!(got[1..].iter().all(|r| *r == Err(ArticleError::Connection)));
        assert!(c.is_broken());
        // A broken connection refuses further work without touching the network.
        assert_eq!(c.bodies(&["m0@t"], 1).await[0], Err(ArticleError::Connection));
    }

    #[tokio::test]
    async fn a_silent_server_times_out() {
        let (s, _) = server_with(1);
        s.fault("m0@t", Fault::Stall);
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        assert_eq!(c.bodies(&["m0@t"], 1).await[0], Err(ArticleError::Connection));
        assert!(c.is_broken());
    }

    #[tokio::test]
    async fn an_unexpected_status_breaks_the_connection() {
        let (s, _) = server_with(1);
        s.fault("m0@t", Fault::WrongCode);
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        assert_eq!(c.bodies(&["m0@t"], 1).await[0], Err(ArticleError::Connection));
        assert!(c.is_broken());
    }

    #[tokio::test]
    async fn login() {
        let (s, _) = server_with(1);
        s.require_auth("bob", "hunter2");
        assert!(Connection::open(s.connect(), Some(("bob", "hunter2")), FAST).await.is_ok());
        assert_eq!(Connection::open(s.connect(), Some(("bob", "wrong")), FAST).await.err(), Some(ClientError::Auth));
        assert_eq!(Connection::open(s.connect(), Some(("eve", "hunter2")), FAST).await.err(), Some(ClientError::Auth));
        // Without credentials the server asks for them and the first BODY is refused as a protocol error.
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        assert_eq!(c.bodies(&["m0@t"], 1).await[0], Err(ArticleError::Connection));
    }

    #[tokio::test]
    async fn an_unavailable_server_is_reported() {
        let (s, _) = server_with(1);
        // Not a "try later" status and not a greeting: the server is simply not usable.
        s.set_greeting(500);
        assert_eq!(Connection::open(s.connect(), None, FAST).await.err(), Some(ClientError::Unavailable(500)));
    }

    #[tokio::test]
    async fn a_try_later_status_is_a_busy_server_not_a_refused_login() {
        let (s, _) = server_with(1);
        // At the greeting: a provider that is full says 502 (or 400/503) before anything else.
        for code in [502, 400, 503] {
            s.set_greeting(code);
            assert_eq!(Connection::open(s.connect(), None, FAST).await.err(), Some(ClientError::Busy(code)));
        }
        s.set_greeting(200);
        // At the login: the same words after AUTHINFO, from a hand-made server.
        let (client, mut server) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            server.write_all(b"200 hi\r\n").await.unwrap();
            let mut line = [0u8; 64];
            let _ = server.read(&mut line).await;
            server.write_all(b"502 too many connections\r\n").await.unwrap();
        });
        let busy = Connection::open(client, Some(("bob", "x")), FAST).await.err();
        assert_eq!(busy, Some(ClientError::Busy(502)));
        // 481 stays what it was: the credentials are wrong.
        s.require_auth("bob", "right");
        assert_eq!(Connection::open(s.connect(), Some(("bob", "wrong")), FAST).await.err(), Some(ClientError::Auth));
    }

    #[tokio::test]
    async fn a_try_later_answer_to_a_body_is_told_apart_and_breaks_the_connection() {
        let (s, _) = server_with(3);
        s.limit_next(1, 502);
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        let got = c.bodies(&["m0@t", "m1@t", "m2@t"], 2).await;
        assert!(got.iter().all(|r| *r == Err(ArticleError::Busy)), "{got:?}");
        assert!(c.is_broken());
        assert_eq!(c.cause(), Some(&ClientError::Busy(502)));
        // A cut connection is not a limit.
        s.fault("m0@t", Fault::CutAfter(10));
        let mut d = Connection::open(s.connect(), None, FAST).await.unwrap();
        assert_eq!(d.bodies(&["m0@t"], 1).await[0], Err(ArticleError::Connection));
        assert!(matches!(d.cause(), Some(ClientError::Io(_))));
        // STAT too.
        s.limit_next(1, 400);
        let mut e = Connection::open(s.connect(), None, FAST).await.unwrap();
        assert_eq!(e.stat("m1@t").await, Err(ClientError::Busy(400)));
    }

    #[tokio::test]
    async fn stat_and_date() {
        let (s, _) = server_with(1);
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        assert!(c.stat("m0@t").await.unwrap());
        assert!(!c.stat("nope@t").await.unwrap());
        c.date().await.unwrap();
        assert!(c.stat("bad id").await.is_err(), "an id that is not a valid message id is never sent");
    }

    #[tokio::test]
    async fn a_hostile_id_is_never_written() {
        let (s, _) = server_with(1);
        let mut c = Connection::open(s.connect(), None, FAST).await.unwrap();
        let got = c.bodies(&["m0@t", "x>\r\nQUIT", "m0@t"], 4).await;
        assert!(got[0].is_ok() && got[2].is_ok());
        assert_eq!(got[1], Err(ArticleError::NotFound));
        assert!(!c.is_broken());
    }

    #[tokio::test]
    async fn an_endless_body_is_cut_off_at_the_cap() {
        let s = MockServer::new();
        s.add_article("big@t", vec![b'a'; 2 * MAX_BODY + 10]);
        let mut c = Connection::open(
            s.connect(),
            None,
            Timeouts { status: Duration::from_secs(5), stall: Duration::from_secs(5) },
        )
        .await
        .unwrap();
        assert_eq!(c.bodies(&["big@t"], 1).await[0], Err(ArticleError::Connection));
        assert!(c.is_broken());
    }

    /// Posters' 4.3 MB articles hit an earlier 4 MiB cap: every connection broke, the provider was
    /// paused and good releases failed as "provider unavailable".
    #[tokio::test]
    async fn a_large_article_is_read_and_one_over_the_cap_leaves_the_connection_usable() {
        let s = MockServer::new();
        let large = data(4_400_000, 3);
        s.add_part("large@t", "f.bin", 4_400_000, (1, 1), 0, &large);
        s.add_article("over@t", vec![b'a'; MAX_BODY + 10]);
        s.add_part("after@t", "f.bin", 10, (1, 1), 0, b"0123456789");
        let mut c = Connection::open(
            s.connect(),
            None,
            Timeouts { status: Duration::from_secs(5), stall: Duration::from_secs(5) },
        )
        .await
        .unwrap();
        let got = c.bodies(&["large@t", "over@t", "after@t"], 2).await;
        assert_eq!(yenc::decode(got[0].as_ref().unwrap()).unwrap().data, large);
        assert_eq!(got[1], Err(ArticleError::TooLarge));
        assert_eq!(yenc::decode(got[2].as_ref().unwrap()).unwrap().data, b"0123456789");
        assert!(!c.is_broken(), "the oversized body was read to its end");
    }

    #[tokio::test]
    async fn a_cancelled_request_leaves_the_connection_unusable() {
        let (s, _) = server_with(1);
        s.fault("m0@t", Fault::Stall);
        let long = Timeouts { status: Duration::from_secs(5), stall: Duration::from_secs(5) };
        let mut c = Connection::open(s.connect(), None, long).await.unwrap();
        let cancelled = tokio::time::timeout(Duration::from_millis(30), c.bodies(&["m0@t"], 1)).await;
        assert!(cancelled.is_err());
        assert!(c.is_busy() && c.is_broken(), "a command is still on the wire");
        assert_eq!(c.bodies(&["m0@t"], 1).await[0], Err(ArticleError::Connection));
    }
}
