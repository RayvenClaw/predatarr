//! The NNTP wire protocol (RFC 3977) without any I/O: status lines, command lines and the
//! dot-terminated multi-line body of a `BODY` answer. The async client feeds socket bytes in and
//! writes the commands out, so every rule here is testable on byte slices.

use zeroize::Zeroizing;

use super::nzb::valid_message_id;

/// Longest status line accepted (RFC 3977 caps a response line at 512 bytes).
pub const MAX_STATUS_LINE: usize = 512;
/// Longest user name or password accepted.
pub const MAX_CREDENTIAL: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NntpError {
    #[error("malformed status line")]
    BadStatus,
    #[error("argument is empty, too long or has a control character")]
    BadArgument,
    #[error("multi-line answer runs past twice its cap of {0} bytes")]
    TooLarge(usize),
    #[error("malformed multi-line terminator")]
    BadTerminator,
}

/// A status line: `<3 digits> <text>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub code: u16,
    pub text: String,
}

/// What a status code means to the fetcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 200/201: the greeting.
    Ready,
    /// 222: the article body follows.
    BodyFollows,
    /// 223: `STAT` found the article.
    Found,
    /// 430: the provider does not have the article.
    NoSuchArticle,
    /// 111: answer to `DATE`.
    Date,
    /// 381: send the password.
    PasswordRequired,
    /// 281: logged in.
    Authenticated,
    /// 480: log in first.
    AuthRequired,
    /// 481/482: credentials refused.
    Denied,
    /// 400/502/503: the server cannot serve this connection right now (too many connections, a
    /// rate limit, a restart). Providers use 502 for both a connection limit and a refusal, so it
    /// is waited out rather than taken for a wrong password; 481/482 are the login refusals.
    Busy,
    /// 403/500-series and anything else a connection should not be reused after.
    Fatal,
    /// A code this client never asks for.
    Other,
}

impl Status {
    pub fn kind(&self) -> Kind {
        match self.code {
            200 | 201 => Kind::Ready,
            222 => Kind::BodyFollows,
            223 => Kind::Found,
            430 => Kind::NoSuchArticle,
            111 => Kind::Date,
            381 => Kind::PasswordRequired,
            281 => Kind::Authenticated,
            480 => Kind::AuthRequired,
            481 | 482 => Kind::Denied,
            400 | 502 | 503 => Kind::Busy,
            403 | 500..=599 => Kind::Fatal,
            _ => Kind::Other,
        }
    }
}

/// Parses one status line, without its line ending.
pub fn parse_status(line: &[u8]) -> Result<Status, NntpError> {
    let line = line.strip_suffix(b"\r\n").or_else(|| line.strip_suffix(b"\n")).unwrap_or(line);
    if line.len() > MAX_STATUS_LINE {
        return Err(NntpError::BadStatus);
    }
    let digits = line.get(..3).ok_or(NntpError::BadStatus)?;
    if !digits.iter().all(u8::is_ascii_digit) {
        return Err(NntpError::BadStatus);
    }
    let rest = line.get(3..).unwrap_or_default();
    if !rest.is_empty() && !rest.starts_with(b" ") {
        return Err(NntpError::BadStatus);
    }
    let code = digits.iter().fold(0u16, |a, d| a.saturating_mul(10).saturating_add(u16::from(d.saturating_sub(b'0'))));
    // The text is for logs only: keep printable ASCII.
    let text: String = rest.iter().filter(|b| (0x20..0x7F).contains(*b)).map(|&b| char::from(b)).collect();
    Ok(Status { code, text: text.trim().to_owned() })
}

fn safe_argument(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_CREDENTIAL && s.bytes().all(|b| b >= 0x20 && b != 0x7F)
}

pub fn body_command(message_id: &str) -> Result<Vec<u8>, NntpError> {
    id_command("BODY", message_id)
}

pub fn stat_command(message_id: &str) -> Result<Vec<u8>, NntpError> {
    id_command("STAT", message_id)
}

fn id_command(verb: &str, message_id: &str) -> Result<Vec<u8>, NntpError> {
    if !valid_message_id(message_id) {
        return Err(NntpError::BadArgument);
    }
    Ok(format!("{verb} <{message_id}>\r\n").into_bytes())
}

pub fn authinfo_user_command(user: &str) -> Result<Vec<u8>, NntpError> {
    if !safe_argument(user) {
        return Err(NntpError::BadArgument);
    }
    Ok(format!("AUTHINFO USER {user}\r\n").into_bytes())
}

/// The command holds the password, so it is wiped when dropped.
pub fn authinfo_pass_command(pass: &str) -> Result<Zeroizing<Vec<u8>>, NntpError> {
    if !safe_argument(pass) {
        return Err(NntpError::BadArgument);
    }
    Ok(Zeroizing::new(format!("AUTHINFO PASS {pass}\r\n").into_bytes()))
}

pub const DATE_COMMAND: &[u8] = b"DATE\r\n";
pub const QUIT_COMMAND: &[u8] = b"QUIT\r\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Inside a line.
    Mid,
    /// After a CR in a line.
    Cr,
    /// At the start of a line.
    LineStart,
    /// A dot at the start of a line: a stuffed dot or the terminator.
    Dot,
    /// ".\r": the terminator needs its LF.
    DotCr,
}

/// What [`MultiLine::feed`] did with the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fed {
    /// All bytes were consumed; more are needed.
    More,
    /// The terminator was found after consuming this many bytes of the input; the rest belongs to
    /// the next answer.
    Done(usize),
}

/// Collects a dot-terminated multi-line answer, undoing dot-stuffing, with a size cap.
///
/// An answer over the cap is still read to its terminator, keeping nothing, so the connection stays
/// in step and usable: one oversized article says nothing about the provider. Only an answer that
/// runs past twice the cap is an error, because then the terminator may never come.
pub struct MultiLine {
    buf: Vec<u8>,
    state: State,
    max: usize,
    /// Bytes dropped after the cap was reached.
    dropped: usize,
}

impl MultiLine {
    /// `max` bounds the unstuffed size.
    pub fn new(max: usize) -> Self {
        MultiLine { buf: Vec::new(), state: State::LineStart, max, dropped: 0 }
    }

    /// Whether the answer was larger than the cap; its body is then empty.
    pub fn overflowed(&self) -> bool {
        self.dropped > 0
    }

    pub fn feed(&mut self, data: &[u8]) -> Result<Fed, NntpError> {
        let mut i = 0usize;
        while let Some(&b) = data.get(i) {
            // Inside a line only its end matters: the rest is taken as it is.
            if matches!(self.state, State::Mid | State::Cr) || (matches!(self.state, State::LineStart) && b != b'.') {
                let rest = data.get(i..).unwrap_or_default();
                let len = memchr::memchr(b'\n', rest).map_or(rest.len(), |n| n.saturating_add(1));
                let line = rest.get(..len).unwrap_or_default();
                self.put_all(line)?;
                self.state = match line.last() {
                    Some(b'\n') => State::LineStart,
                    Some(b'\r') => State::Cr,
                    _ => State::Mid,
                };
                i = i.saturating_add(len);
                continue;
            }
            match (self.state, b) {
                (State::Dot, b'\r') => self.state = State::DotCr,
                (State::Dot, b'\n') => return Ok(Fed::Done(i.saturating_add(1))),
                (State::DotCr, b'\n') => return Ok(Fed::Done(i.saturating_add(1))),
                (State::DotCr, _) => return Err(NntpError::BadTerminator),
                (State::Dot, b'.') => {
                    self.put(b'.')?;
                    self.state = State::Mid;
                }
                (State::Dot, _) => {
                    // A dot that was not stuffed: keep it.
                    self.put(b'.')?;
                    self.byte(b)?;
                }
                (State::LineStart, b'.') => self.state = State::Dot,
                _ => self.byte(b)?,
            }
            i = i.saturating_add(1);
        }
        Ok(Fed::More)
    }

    /// [`Self::put`] for many bytes.
    fn put_all(&mut self, bytes: &[u8]) -> Result<(), NntpError> {
        if self.dropped == 0 && self.buf.len().saturating_add(bytes.len()) <= self.max {
            self.buf.extend_from_slice(bytes);
            return Ok(());
        }
        bytes.iter().try_for_each(|b| self.put(*b))
    }

    /// A byte that is data, with the line-tracking state update.
    fn byte(&mut self, b: u8) -> Result<(), NntpError> {
        self.put(b)?;
        self.state = match (self.state, b) {
            (_, b'\n') => State::LineStart,
            (_, b'\r') => State::Cr,
            _ => State::Mid,
        };
        Ok(())
    }

    fn put(&mut self, b: u8) -> Result<(), NntpError> {
        if self.dropped > 0 || self.buf.len() >= self.max {
            if self.dropped == 0 {
                self.buf = Vec::new();
            }
            self.dropped = self.dropped.saturating_add(1);
            if self.dropped > self.max {
                return Err(NntpError::TooLarge(self.max));
            }
            return Ok(());
        }
        self.buf.push(b);
        Ok(())
    }

    /// The answer so far (complete once `feed` returned [`Fed::Done`]).
    pub fn into_body(self) -> Vec<u8> {
        self.buf
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    #[test]
    fn status_lines() {
        let s = parse_status(b"222 0 <a@b> body follows\r\n").unwrap();
        assert_eq!((s.code, s.kind()), (222, Kind::BodyFollows));
        assert_eq!(s.text, "0 <a@b> body follows");
        assert_eq!(parse_status(b"430").unwrap().kind(), Kind::NoSuchArticle);
        assert_eq!(parse_status(b"481 bad").unwrap().kind(), Kind::Denied);
        assert_eq!(parse_status(b"482 x").unwrap().kind(), Kind::Denied);
        for busy in [&b"502 too many connections"[..], b"400 shutting down", b"503 fault"] {
            assert_eq!(parse_status(busy).unwrap().kind(), Kind::Busy, "{busy:?}");
        }
        assert_eq!(parse_status(b"403 no").unwrap().kind(), Kind::Fatal);
        assert_eq!(parse_status(b"500 boom").unwrap().kind(), Kind::Fatal);
        assert_eq!(parse_status(b"223 0 <a@b>").unwrap().kind(), Kind::Found);
        assert_eq!(parse_status(b"200 hello").unwrap().kind(), Kind::Ready);
        assert_eq!(parse_status(b"211 x").unwrap().kind(), Kind::Other);
        for bad in [&b""[..], b"22", b"2x2 ok", b"2222 ok", b"abc", b"222ok"] {
            assert_eq!(parse_status(bad), Err(NntpError::BadStatus), "{bad:?}");
        }
        assert_eq!(parse_status(&vec![b'2'; 600]), Err(NntpError::BadStatus));
    }

    #[test]
    fn status_text_drops_control_bytes() {
        let s = parse_status(b"200 hi\x1b[31m there\r\n").unwrap();
        assert!(!s.text.contains('\x1b'));
    }

    #[test]
    fn commands_are_built_and_injection_is_refused() {
        assert_eq!(body_command("a@b").unwrap(), b"BODY <a@b>\r\n");
        assert_eq!(stat_command("a@b").unwrap(), b"STAT <a@b>\r\n");
        assert_eq!(authinfo_user_command("bob").unwrap(), b"AUTHINFO USER bob\r\n");
        assert_eq!(authinfo_pass_command("p w").unwrap().as_slice(), b"AUTHINFO PASS p w\r\n");
        for bad in ["a>\r\nQUIT", "a b", "", "<a@b>", "a\nb"] {
            assert_eq!(body_command(bad), Err(NntpError::BadArgument), "{bad:?}");
        }
        for bad in ["", "a\r\nQUIT", "a\0b", &"x".repeat(257)] {
            assert_eq!(authinfo_user_command(bad), Err(NntpError::BadArgument));
            assert!(authinfo_pass_command(bad).is_err());
        }
    }

    fn collect(chunks: &[&[u8]], max: usize) -> Result<(Vec<u8>, usize), NntpError> {
        let mut m = MultiLine::new(max);
        for (n, c) in chunks.iter().enumerate() {
            if let Fed::Done(used) = m.feed(c)? {
                assert_eq!(n, chunks.len() - 1, "terminator before the last chunk");
                return Ok((m.into_body(), used));
            }
        }
        panic!("no terminator");
    }

    #[test]
    fn unstuffs_dots_and_stops_at_the_terminator() {
        let (body, used) = collect(&[b"line1\r\n..dot\r\n.\r\nNEXT"], 100).unwrap();
        assert_eq!(body, b"line1\r\n.dot\r\n");
        assert_eq!(used, b"line1\r\n..dot\r\n.\r\n".len(), "the next answer is left alone");
    }

    #[test]
    fn splitting_the_input_anywhere_gives_the_same_body() {
        let wire = b"=ybegin x\r\n.hidden dot\r\n..\r\na.b\r\n...\r\n=yend\r\n.\r\n";
        let whole = collect(&[wire], 1000).unwrap().0;
        // "..\r\n" is a stuffed ".", "...\r\n" a stuffed "..", and ".hidden" (not stuffed) keeps its dot.
        assert_eq!(whole, b"=ybegin x\r\n.hidden dot\r\n.\r\na.b\r\n..\r\n=yend\r\n".to_vec());
        for cut in 1..wire.len() {
            let (a, b) = wire.split_at(cut);
            assert_eq!(collect(&[a, b], 1000).unwrap().0, whole, "cut at {cut}");
        }
        for cut in 1..wire.len() - 1 {
            let (a, rest) = wire.split_at(cut);
            let (b, c) = rest.split_at(rest.len() / 2);
            assert_eq!(collect(&[a, b, c], 1000).unwrap().0, whole, "cuts at {cut}");
        }
    }

    #[test]
    fn a_bare_lf_terminator_works_and_a_broken_one_is_an_error() {
        assert_eq!(collect(&[b"x\n.\n"], 10).unwrap().0, b"x\n");
        let mut m = MultiLine::new(10);
        assert_eq!(m.feed(b".\rX"), Err(NntpError::BadTerminator));
    }

    #[test]
    fn the_size_cap_holds() {
        // Over the cap: read to the terminator, keep nothing, leave the next answer alone.
        let mut m = MultiLine::new(8);
        assert_eq!(m.feed(b"0123456789\r\n.\r\nNEXT"), Ok(Fed::Done(15)));
        assert!(m.overflowed());
        assert!(m.into_body().is_empty());
        let mut m = MultiLine::new(4);
        assert_eq!(m.feed(b"abcd"), Ok(Fed::More));
        assert!(!m.overflowed(), "exactly the cap fits");
        assert_eq!(m.feed(b"e"), Ok(Fed::More));
        assert!(m.overflowed());
        // Past twice the cap the terminator may never come.
        assert_eq!(m.feed(b"fgh"), Ok(Fed::More));
        assert_eq!(m.feed(b"i"), Err(NntpError::TooLarge(4)));
        let mut m = MultiLine::new(5);
        assert_eq!(m.feed(b"abcd\n.\n"), Ok(Fed::Done(7)));
        assert!(!m.overflowed());
        assert_eq!(m.into_body(), b"abcd\n");
    }
}
