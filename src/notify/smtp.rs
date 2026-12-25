//! A small SMTP submission client for notifications (docs/specs/notifications.md §4.3): implicit TLS
//! or STARTTLS, never plain text, certificates checked against the bundled roots, through the
//! channel's proxy. One message per connection; the body is base64, so no line of it can end the
//! data early or exceed a server's line limit.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

use super::channel::SmtpSecurity;
use crate::proxy::{self, Endpoint};
use crate::usenet::connect::{ConnectError, connect_via};

/// Longest wait for one answer of the server.
const REPLY_TIMEOUT: Duration = Duration::from_secs(20);
/// A reply line longer than this is not SMTP (RFC 5321 allows 512).
const MAX_LINE: u64 = 2048;
/// Lines of one multi-line reply (EHLO lists a dozen).
const MAX_LINES: usize = 64;
/// What the client calls itself: an address literal, so no host name of this machine leaves it.
const HELO: &str = "[127.0.0.1]";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SmtpError {
    #[error("the mail server could not be reached")]
    Unreachable,
    #[error("the mail server did not answer in time")]
    Timeout,
    #[error("the TLS handshake with the mail server failed")]
    Tls,
    #[error("the proxy did not connect")]
    Proxy,
    #[error("the mail server does not offer STARTTLS")]
    NoStarttls,
    #[error("the mail server offers no login this client speaks")]
    AuthUnsupported,
    #[error("the mail server refused the login")]
    AuthFailed,
    #[error("the mail server refused the message")]
    Rejected,
    #[error("the mail server is busy; it asked to try later")]
    Busy,
    #[error("the mail server's answer makes no sense")]
    Protocol,
}

impl SmtpError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Timeout => "timeout",
            Self::Tls => "tls",
            Self::Proxy => "proxy",
            Self::NoStarttls => "no_starttls",
            Self::AuthUnsupported => "auth_unsupported",
            Self::AuthFailed => "auth_failed",
            Self::Rejected => "rejected",
            Self::Busy => "busy",
            Self::Protocol => "protocol",
        }
    }
}

impl From<ConnectError> for SmtpError {
    fn from(e: ConnectError) -> Self {
        match e {
            ConnectError::Timeout => Self::Timeout,
            ConnectError::Tls | ConnectError::BadCa(_) => Self::Tls,
            ConnectError::Proxy(_) => Self::Proxy,
            ConnectError::Tcp | ConnectError::BadHost => Self::Unreachable,
        }
    }
}

impl From<std::io::Error> for SmtpError {
    fn from(_: std::io::Error) -> Self {
        Self::Protocol
    }
}

/// Where to send and as whom. Addresses were checked by `channel::valid_address`.
pub struct Server<'a> {
    pub host: &'a str,
    pub port: u16,
    pub security: SmtpSecurity,
    pub login: Option<(&'a str, &'a str)>,
}

pub struct Mail<'a> {
    pub from: &'a str,
    pub to: &'a [String],
    pub subject: &'a str,
    pub body: &'a str,
    /// Unix seconds, for the `Date` header.
    pub at: i64,
}

/// Sends `mail`. `tls` holds the roots the server's certificate is checked against.
pub async fn send(
    proxy: Option<&Endpoint>,
    server: &Server<'_>,
    mail: &Mail<'_>,
    tls: &Arc<rustls::ClientConfig>,
) -> Result<(), SmtpError> {
    match server.security {
        SmtpSecurity::Tls => {
            let stream = connect_via(proxy, server.host, server.port, tls).await?;
            let mut c = Conn::new(stream);
            c.expect(&[220]).await?;
            c.session(server, mail).await
        }
        SmtpSecurity::Starttls => {
            let name = ServerName::try_from(server.host.to_owned()).map_err(|_| SmtpError::Unreachable)?;
            let raw = proxy::dial(proxy, server.host, server.port)
                .await
                .map_err(|e| SmtpError::from(ConnectError::from(e)))?;
            let mut c = Conn::new(raw);
            c.expect(&[220]).await?;
            let caps = c.ehlo().await?;
            if !caps.iter().any(|l| l.eq_ignore_ascii_case("STARTTLS")) {
                return Err(SmtpError::NoStarttls);
            }
            c.command("STARTTLS", &[220]).await?;
            // Anything the server sent after its 220 arrived unprotected and must not be read as
            // an answer inside TLS (the STARTTLS command injection attack).
            if !c.io.buffer().is_empty() {
                return Err(SmtpError::Protocol);
            }
            let tls_stream =
                timeout(REPLY_TIMEOUT, TlsConnector::from(Arc::clone(tls)).connect(name, c.io.into_inner()))
                    .await
                    .map_err(|_| SmtpError::Timeout)?
                    .map_err(|_| SmtpError::Tls)?;
            Conn::new(tls_stream).session(server, mail).await
        }
    }
}

struct Conn<S> {
    io: BufReader<S>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Conn<S> {
    fn new(stream: S) -> Self {
        Self { io: BufReader::new(stream) }
    }

    /// One whole reply: its code and the text of each line.
    async fn reply(&mut self) -> Result<(u16, Vec<String>), SmtpError> {
        timeout(REPLY_TIMEOUT, async {
            let mut lines = Vec::new();
            loop {
                let mut raw = Vec::new();
                (&mut self.io).take(MAX_LINE).read_until(b'\n', &mut raw).await?;
                if !raw.ends_with(b"\n") || lines.len() >= MAX_LINES {
                    return Err(SmtpError::Protocol);
                }
                let line = String::from_utf8_lossy(&raw).trim_end_matches(['\r', '\n']).to_owned();
                let code = line.get(..3).and_then(|c| c.parse::<u16>().ok()).ok_or(SmtpError::Protocol)?;
                let more = match line.as_bytes().get(3) {
                    Some(b'-') => true,
                    Some(b' ') | None => false,
                    Some(_) => return Err(SmtpError::Protocol),
                };
                lines.push(line.get(4..).unwrap_or_default().to_owned());
                if !more {
                    return Ok((code, lines));
                }
            }
        })
        .await
        .map_err(|_| SmtpError::Timeout)?
    }

    async fn expect(&mut self, ok: &[u16]) -> Result<Vec<String>, SmtpError> {
        let (code, lines) = self.reply().await?;
        if ok.contains(&code) {
            return Ok(lines);
        }
        Err(match code {
            400..=499 => SmtpError::Busy,
            500..=599 => SmtpError::Rejected,
            _ => SmtpError::Protocol,
        })
    }

    async fn write(&mut self, data: &[u8]) -> Result<(), SmtpError> {
        timeout(REPLY_TIMEOUT, async {
            self.io.get_mut().write_all(data).await?;
            self.io.get_mut().flush().await
        })
        .await
        .map_err(|_| SmtpError::Timeout)?
        .map_err(|_| SmtpError::Protocol)
    }

    async fn command(&mut self, line: &str, ok: &[u16]) -> Result<Vec<String>, SmtpError> {
        self.write(format!("{line}\r\n").as_bytes()).await?;
        self.expect(ok).await
    }

    /// `EHLO`; the extensions it lists, upper-cased.
    async fn ehlo(&mut self) -> Result<Vec<String>, SmtpError> {
        let lines = self.command(&format!("EHLO {HELO}"), &[250]).await?;
        Ok(lines.into_iter().skip(1).map(|l| l.to_ascii_uppercase()).collect())
    }

    async fn session(mut self, server: &Server<'_>, mail: &Mail<'_>) -> Result<(), SmtpError> {
        let caps = self.ehlo().await?;
        if let Some((user, pass)) = server.login {
            let mechs: Vec<&str> = caps
                .iter()
                .filter_map(|l| l.strip_prefix("AUTH ").or_else(|| l.strip_prefix("AUTH=")))
                .flat_map(str::split_whitespace)
                .collect();
            let auth = |code| if code == 535 || code == 534 { SmtpError::AuthFailed } else { SmtpError::Rejected };
            if mechs.contains(&"PLAIN") {
                let token = B64.encode(format!("\0{user}\0{pass}"));
                self.write(format!("AUTH PLAIN {token}\r\n").as_bytes()).await?;
                let (code, _) = self.reply().await?;
                if code != 235 {
                    return Err(auth(code));
                }
            } else if mechs.contains(&"LOGIN") {
                self.command("AUTH LOGIN", &[334]).await?;
                self.command(&B64.encode(user), &[334]).await?;
                self.write(format!("{}\r\n", B64.encode(pass)).as_bytes()).await?;
                let (code, _) = self.reply().await?;
                if code != 235 {
                    return Err(auth(code));
                }
            } else {
                return Err(SmtpError::AuthUnsupported);
            }
        }
        self.command(&format!("MAIL FROM:<{}>", mail.from), &[250]).await?;
        for to in mail.to {
            self.command(&format!("RCPT TO:<{to}>"), &[250, 251]).await?;
        }
        self.command("DATA", &[354]).await?;
        self.write(message(mail).as_bytes()).await?;
        self.expect(&[250]).await?;
        // The message is accepted; how the goodbye goes no longer matters.
        let _ = self.command("QUIT", &[221]).await;
        Ok(())
    }
}

/// `Tue, 03 Nov 2026 03:00:00 +0000`.
fn rfc2822(ts: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (days, secs) = (ts.div_euclid(86_400), ts.rem_euclid(86_400));
    let Some(date) = crate::date::Date::from_unix_day(days) else { return "Thu, 01 Jan 1970 00:00:00 +0000".into() };
    let weekday = DAYS.get(usize::try_from(days.rem_euclid(7)).unwrap_or(0)).copied().unwrap_or("Thu");
    let month = MONTHS.get(usize::from(date.month()).saturating_sub(1)).copied().unwrap_or("Jan");
    format!(
        "{weekday}, {:02} {month} {} {:02}:{:02}:{:02} +0000",
        date.day(),
        date.year(),
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// A header value: plain when it is printable ASCII, else RFC 2047 base64 words.
fn header_text(s: &str) -> String {
    if s.bytes().all(|b| (0x20..0x7f).contains(&b)) { s.to_owned() } else { format!("=?UTF-8?B?{}?=", B64.encode(s)) }
}

/// The message as sent after `DATA`, ending with the lone dot.
fn message(mail: &Mail<'_>) -> String {
    let id = crate::hex::encode(crate::secrets::random_bytes::<12>());
    let domain = mail.from.rsplit_once('@').map_or("predatarr.invalid", |(_, d)| d);
    let mut out = format!(
        "Date: {}\r\nFrom: <{}>\r\nTo: {}\r\nSubject: {}\r\nMessage-ID: <{id}@{domain}>\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\
         Auto-Submitted: auto-generated\r\n\r\n",
        rfc2822(mail.at),
        mail.from,
        mail.to.iter().map(|t| format!("<{t}>")).collect::<Vec<_>>().join(", "),
        header_text(mail.subject),
    );
    let body = B64.encode(mail.body.replace("\r\n", "\n").replace('\n', "\r\n"));
    for chunk in body.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push_str("\r\n");
    }
    out.push_str(".\r\n");
    out
}

#[cfg(test)]
mod tests {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    use super::*;

    fn acceptor() -> (TlsAcceptor, Arc<rustls::ClientConfig>) {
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
        let client = crate::usenet::connect::tls_config(Some(cert_pem.as_bytes())).unwrap();
        (TlsAcceptor::from(Arc::new(cfg)), client)
    }

    /// A scripted server: answers each command it reads with the next canned reply, records what it
    /// read. `starttls` upgrades after the reply to `STARTTLS`; `junk` is sent with that reply.
    async fn server(
        starttls: bool,
        ehlo: &'static str,
        junk: &'static str,
    ) -> (u16, Arc<rustls::ClientConfig>, tokio::task::JoinHandle<String>) {
        let (acceptor, client) = acceptor();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut log = String::new();
            if starttls {
                let mut plain = BufReader::new(tcp);
                plain.get_mut().write_all(b"220 hi\r\n").await.unwrap();
                let mut line = String::new();
                plain.read_line(&mut line).await.unwrap();
                log += &line;
                plain.get_mut().write_all(ehlo.as_bytes()).await.unwrap();
                line.clear();
                if plain.read_line(&mut line).await.unwrap() == 0 {
                    return log;
                }
                log += &line;
                plain.get_mut().write_all(format!("220 go ahead\r\n{junk}").as_bytes()).await.unwrap();
                let Ok(tls) = acceptor.accept(plain.into_inner()).await else { return log + "NO TLS" };
                log + &dialogue(tls, ehlo, false).await
            } else {
                let tls = acceptor.accept(tcp).await.unwrap();
                log + &dialogue(tls, ehlo, true).await
            }
        });
        (port, client, task)
    }

    async fn dialogue<S: AsyncRead + AsyncWrite + Unpin>(s: S, ehlo: &str, greet: bool) -> String {
        let mut io = BufReader::new(s);
        let mut log = String::new();
        if greet {
            io.get_mut().write_all(b"220 hi\r\n").await.unwrap();
        }
        let mut data = false;
        loop {
            let mut line = String::new();
            if io.read_line(&mut line).await.unwrap_or(0) == 0 {
                return log;
            }
            log += &line;
            if data {
                if line == ".\r\n" {
                    data = false;
                    io.get_mut().write_all(b"250 queued\r\n").await.unwrap();
                }
                continue;
            }
            let reply = match line.split_whitespace().next().unwrap_or("") {
                "EHLO" => ehlo.to_owned(),
                "AUTH" if line.contains(&B64.encode("\0u\0wrong")) => "535 no\r\n".into(),
                "AUTH" => "235 ok\r\n".into(),
                "DATA" => {
                    data = true;
                    "354 go\r\n".into()
                }
                "QUIT" => {
                    io.get_mut().write_all(b"221 bye\r\n").await.unwrap();
                    return log;
                }
                _ => "250 ok\r\n".into(),
            };
            io.get_mut().write_all(reply.as_bytes()).await.unwrap();
        }
    }

    fn mail(to: &[String]) -> Mail<'_> {
        Mail {
            from: "p@example.org",
            to,
            subject: "Sign-in locked – ä",
            body: "line one\n.\nline three",
            at: 1_793_250_620,
        }
    }

    const EHLO: &str = "250-mail.test\r\n250-AUTH LOGIN PLAIN\r\n250-STARTTLS\r\n250 8BITMIME\r\n";

    #[tokio::test]
    async fn implicit_tls_with_a_login_delivers_one_base64_message() {
        let (port, tls, task) = server(false, EHLO, "").await;
        let to = vec!["a@example.org".to_owned(), "b@example.org".to_owned()];
        let srv = Server { host: "localhost", port, security: SmtpSecurity::Tls, login: Some(("u", "pw")) };
        send(None, &srv, &mail(&to), &tls).await.unwrap();
        let log = task.await.unwrap();
        assert!(log.contains("EHLO [127.0.0.1]\r\n"));
        assert!(log.contains(&format!("AUTH PLAIN {}\r\n", B64.encode("\0u\0pw"))));
        assert!(
            log.contains("MAIL FROM:<p@example.org>\r\nRCPT TO:<a@example.org>\r\nRCPT TO:<b@example.org>\r\nDATA\r\n")
        );
        assert!(log.contains("Subject: =?UTF-8?B?"), "{log}");
        assert!(log.contains("Date: Thu, 29 Oct 2026 05:10:20 +0000\r\n"), "{log}");
        assert!(log.contains(&B64.encode("line one\r\n.\r\nline three")[..20]));
        assert_eq!(log.matches("\r\n.\r\n").count(), 1, "the body's own dot cannot end the data");
        assert!(log.ends_with("QUIT\r\n"));
    }

    #[tokio::test]
    async fn starttls_upgrades_before_the_login_is_sent() {
        let (port, tls, task) = server(true, EHLO, "").await;
        let to = vec!["a@example.org".to_owned()];
        let srv = Server { host: "localhost", port, security: SmtpSecurity::Starttls, login: Some(("u", "pw")) };
        send(None, &srv, &mail(&to), &tls).await.unwrap();
        let log = task.await.unwrap();
        let (plain, secure) = log.split_once("STARTTLS\r\n").unwrap();
        assert!(!plain.contains("AUTH") && secure.contains("AUTH PLAIN") && secure.starts_with("EHLO"));
    }

    #[tokio::test]
    async fn no_starttls_offered_means_nothing_is_sent() {
        let (port, tls, task) = server(true, "250-mail.test\r\n250 AUTH PLAIN\r\n", "").await;
        let to = vec!["a@example.org".to_owned()];
        let srv = Server { host: "localhost", port, security: SmtpSecurity::Starttls, login: Some(("u", "pw")) };
        assert_eq!(send(None, &srv, &mail(&to), &tls).await, Err(SmtpError::NoStarttls));
        assert!(!task.await.unwrap().contains("AUTH"));
    }

    #[tokio::test]
    async fn an_answer_slipped_in_before_tls_is_refused() {
        let (port, tls, _task) = server(true, EHLO, "250 injected\r\n").await;
        let to = vec!["a@example.org".to_owned()];
        let srv = Server { host: "localhost", port, security: SmtpSecurity::Starttls, login: None };
        assert_eq!(send(None, &srv, &mail(&to), &tls).await, Err(SmtpError::Protocol));
    }

    #[tokio::test]
    async fn a_refused_login_and_a_certificate_for_another_name_fail_closed() {
        let (port, tls, _task) = server(false, EHLO, "").await;
        let to = vec!["a@example.org".to_owned()];
        let srv = Server { host: "localhost", port, security: SmtpSecurity::Tls, login: Some(("u", "wrong")) };
        assert_eq!(send(None, &srv, &mail(&to), &tls).await, Err(SmtpError::AuthFailed));

        let (port, _, _task) = server(false, EHLO, "").await;
        let roots_only = crate::usenet::connect::tls_config(None).unwrap();
        let srv = Server { host: "localhost", port, security: SmtpSecurity::Tls, login: None };
        assert_eq!(send(None, &srv, &mail(&to), &roots_only).await, Err(SmtpError::Tls));
    }

    #[test]
    fn dates_and_headers() {
        assert_eq!(rfc2822(0), "Thu, 01 Jan 1970 00:00:00 +0000");
        assert_eq!(rfc2822(1_793_250_620), "Thu, 29 Oct 2026 05:10:20 +0000");
        assert_eq!(header_text("plain"), "plain");
        assert_eq!(header_text("ä"), "=?UTF-8?B?w6Q=?=");
    }
}
