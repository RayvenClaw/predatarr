//! yEnc article decoding (and encoding, for tests and the mock server). Pure: the input is the
//! article body with NNTP dot-stuffing already removed.
//!
//! Format: `=ybegin part=1 total=3 line=128 size=<file bytes> name=<name>`, for a multi-part file
//! `=ypart begin=<1-based first byte> end=<1-based last byte>`, the encoded data lines, then
//! `=yend size=<part bytes> part=1 pcrc32=<hex>` (`crc32=` for a single-part file).
//! A byte `b` is sent as `b + 42`; NUL, LF, CR and `=` are sent as `=` followed by `(b + 42) + 64`.

use super::crc32::crc32;

/// Largest file size a header may declare (1 TiB).
pub const MAX_FILE_SIZE: u64 = 1 << 40;
/// Largest single part (a normal article is 0.5–1 MiB).
pub const MAX_PART_SIZE: u64 = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum YencError {
    #[error("no =ybegin line")]
    NoBegin,
    #[error("no =yend line (truncated article)")]
    NoEnd,
    #[error("bad header: {0}")]
    BadHeader(&'static str),
    #[error("data line ends in a lone escape")]
    BadEscape,
    #[error("decoded {got} bytes, header says {want}")]
    SizeMismatch { got: u64, want: u64 },
    #[error("part checksum mismatch")]
    CrcMismatch,
}

/// One decoded article.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    /// Size of the whole file.
    pub file_size: u64,
    /// 1-based part number (1 for a single-part file).
    pub part: u32,
    pub total: Option<u32>,
    /// Zero-based offset of `data` in the file.
    pub begin: u64,
    pub data: Vec<u8>,
    /// Whether the article carried a checksum that matched. A mismatch is an error, not `false`.
    pub crc_verified: bool,
}

/// Decodes one article body.
pub fn decode(body: &[u8]) -> Result<Part, YencError> {
    let mut lines = lines(body).map(strip_cr);

    let begin_line = lines.by_ref().find_map(|l| keyword(l, b"=ybegin ")).ok_or(YencError::NoBegin)?;
    let hdr = Params::parse(begin_line);
    let file_size = hdr.num(b"size").ok_or(YencError::BadHeader("ybegin size"))?;
    if file_size == 0 || file_size > MAX_FILE_SIZE {
        return Err(YencError::BadHeader("ybegin size out of range"));
    }
    let part = match hdr.num(b"part") {
        Some(p) => u32::try_from(p).map_err(|_| YencError::BadHeader("ybegin part"))?,
        None => 1,
    };
    let total = match hdr.num(b"total") {
        Some(t) => Some(u32::try_from(t).map_err(|_| YencError::BadHeader("ybegin total"))?),
        None => None,
    };
    let multipart = hdr.num(b"part").is_some();
    let name = String::from_utf8_lossy(hdr.name).into_owned();

    // 1-based inclusive range of this part in the file.
    let (first, last) = if multipart {
        let next = lines.next().ok_or(YencError::NoEnd)?;
        let p = keyword(next, b"=ypart ").ok_or(YencError::BadHeader("missing ypart"))?;
        let ph = Params::parse(p);
        let b = ph.num(b"begin").ok_or(YencError::BadHeader("ypart begin"))?;
        let e = ph.num(b"end").ok_or(YencError::BadHeader("ypart end"))?;
        (b, e)
    } else {
        (1, file_size)
    };
    if first == 0 || last < first || last > file_size {
        return Err(YencError::BadHeader("ypart range"));
    }
    let want = last.checked_sub(first).and_then(|d| d.checked_add(1)).ok_or(YencError::BadHeader("ypart range"))?;
    if want > MAX_PART_SIZE {
        return Err(YencError::BadHeader("part too large"));
    }
    let cap = usize::try_from(want).map_err(|_| YencError::BadHeader("part too large"))?;

    let mut data = Vec::with_capacity(cap);
    let mut end_line = None;
    for line in lines {
        if let Some(rest) = keyword(line, b"=yend ") {
            end_line = Some(rest);
            break;
        }
        decode_line(line, &mut data)?;
        if data.len() > cap {
            return Err(YencError::SizeMismatch { got: data.len() as u64, want });
        }
    }
    let end = Params::parse(end_line.ok_or(YencError::NoEnd)?);

    let got = data.len() as u64;
    if got != want {
        return Err(YencError::SizeMismatch { got, want });
    }
    if let Some(sz) = end.num(b"size")
        && sz != got
    {
        return Err(YencError::SizeMismatch { got, want: sz });
    }

    // Part checksum; a single-part file may only carry the whole-file one, which is the same value.
    let expected = end.hex(b"pcrc32").or_else(|| if multipart { None } else { end.hex(b"crc32") });
    let crc_verified = match expected {
        Some(c) if c == crc32(&data) => true,
        Some(_) => return Err(YencError::CrcMismatch),
        None => false,
    };

    Ok(Part {
        name,
        file_size,
        part,
        total,
        begin: first.checked_sub(1).ok_or(YencError::BadHeader("ypart begin"))?,
        data,
        crc_verified,
    })
}

fn decode_line(line: &[u8], out: &mut Vec<u8>) -> Result<(), YencError> {
    let mut rest = line;
    // One byte in sixty is escaped: what lies between is shifted in one go.
    while let Some(at) = memchr::memchr(b'=', rest) {
        let (plain, escaped) = rest.split_at(at);
        out.extend(plain.iter().map(|b| b.wrapping_sub(42)));
        let v = escaped.get(1).ok_or(YencError::BadEscape)?;
        out.push(v.wrapping_sub(64).wrapping_sub(42));
        rest = escaped.get(2..).unwrap_or_default();
    }
    out.extend(rest.iter().map(|b| b.wrapping_sub(42)));
    Ok(())
}

/// The lines of an article body, without their ends.
fn lines(body: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = Some(body);
    std::iter::from_fn(move || {
        let text = rest?;
        match memchr::memchr(b'\n', text) {
            Some(at) => {
                rest = text.get(at.saturating_add(1)..);
                text.get(..at)
            }
            None => rest.take(),
        }
    })
}

fn strip_cr(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// The text after `key` when `line` starts with it.
fn keyword<'a>(line: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    line.strip_prefix(key)
}

/// The `key=value` pairs of a header line. `name=` runs to the end of the line.
struct Params<'a> {
    pairs: &'a [u8],
    name: &'a [u8],
}

impl<'a> Params<'a> {
    fn parse(line: &'a [u8]) -> Self {
        const NAME: &[u8] = b"name=";
        const SEP_NAME: &[u8] = b" name=";
        if let Some(rest) = line.strip_prefix(NAME) {
            return Params { pairs: &[], name: rest };
        }
        match line.windows(SEP_NAME.len()).position(|w| w == SEP_NAME) {
            Some(p) => Params {
                pairs: line.get(..p).unwrap_or_default(),
                name: line.get(p.saturating_add(SEP_NAME.len())..).unwrap_or_default(),
            },
            None => Params { pairs: line, name: &[] },
        }
    }

    fn get(&self, key: &[u8]) -> Option<&'a [u8]> {
        self.pairs.split(|&b| b == b' ').find_map(|tok| {
            let rest = tok.strip_prefix(key)?;
            rest.strip_prefix(b"=")
        })
    }

    fn num(&self, key: &[u8]) -> Option<u64> {
        std::str::from_utf8(self.get(key)?).ok()?.parse().ok()
    }

    fn hex(&self, key: &[u8]) -> Option<u32> {
        let v = std::str::from_utf8(self.get(key)?).ok()?;
        if v.is_empty() || v.len() > 8 {
            return None;
        }
        u32::from_str_radix(v, 16).ok()
    }
}

/// Encodes one part of a file. `begin` is the zero-based offset of `data`; `total` is the number
/// of parts (`None` writes a single-part article). Used by tests and the mock NNTP server.
pub fn encode(
    name: &str,
    file_size: u64,
    part: u32,
    total: Option<u32>,
    begin: u64,
    data: &[u8],
    line_len: usize,
) -> Vec<u8> {
    let line_len = line_len.clamp(16, 1024);
    let mut out = Vec::with_capacity(data.len().saturating_add(data.len() / 16).saturating_add(256));
    let multipart = total.is_some();
    match total {
        Some(t) => out.extend_from_slice(
            format!("=ybegin part={part} total={t} line={line_len} size={file_size} name={name}\r\n").as_bytes(),
        ),
        None => out.extend_from_slice(format!("=ybegin line={line_len} size={file_size} name={name}\r\n").as_bytes()),
    }
    if multipart {
        let first = begin.saturating_add(1);
        let last = begin.saturating_add(data.len() as u64);
        out.extend_from_slice(format!("=ypart begin={first} end={last}\r\n").as_bytes());
    }
    let mut col = 0usize;
    for (i, &b) in data.iter().enumerate() {
        let o = b.wrapping_add(42);
        let edge = col == 0 || col.saturating_add(2) >= line_len || i.saturating_add(1) == data.len();
        let critical =
            matches!(o, 0 | 10 | 13 | b'=') || (edge && matches!(o, b'\t' | b' ')) || (col == 0 && o == b'.');
        if critical {
            out.push(b'=');
            out.push(o.wrapping_add(64));
            col = col.saturating_add(2);
        } else {
            out.push(o);
            col = col.saturating_add(1);
        }
        if col >= line_len {
            out.extend_from_slice(b"\r\n");
            col = 0;
        }
    }
    if col != 0 {
        out.extend_from_slice(b"\r\n");
    }
    let crc = crc32(data);
    let crc_key = if multipart { "pcrc32" } else { "crc32" };
    let part_attr = if multipart { format!(" part={part}") } else { String::new() };
    out.extend_from_slice(format!("=yend size={}{part_attr} {crc_key}={crc:08x}\r\n", data.len()).as_bytes());
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    /// Deterministic pseudo-random bytes (xorshift), so a failure reproduces.
    fn bytes(seed: u64, n: usize) -> Vec<u8> {
        let mut s = seed | 1;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn every_byte_value_round_trips() {
        let data: Vec<u8> = (0..=255u8).collect();
        let enc = encode("all.bin", 256, 1, None, 0, &data, 128);
        let got = decode(&enc).unwrap();
        assert_eq!(got.data, data);
        assert_eq!(got.name, "all.bin");
        assert_eq!((got.file_size, got.part, got.begin, got.crc_verified), (256, 1, 0, true));
    }

    #[test]
    fn random_data_round_trips_at_many_line_lengths() {
        for (seed, len, line) in
            [(1, 1, 16), (2, 100, 16), (3, 4096, 128), (4, 70_001, 64), (5, 5000, 1024), (6, 333, 17)]
        {
            let data = bytes(seed, len);
            let enc = encode("r.bin", len as u64, 1, None, 0, &data, line);
            assert_eq!(decode(&enc).unwrap().data, data, "seed {seed} len {len} line {line}");
            assert!(enc.split(|&b| b == b'\n').all(|l| l.len() <= line + 2 + 64), "line length is bounded");
        }
    }

    #[test]
    fn a_part_carries_its_offset() {
        let data = bytes(9, 1000);
        let enc = encode("movie.mkv", 5000, 3, Some(5), 2000, &data, 128);
        let got = decode(&enc).unwrap();
        assert_eq!((got.part, got.total, got.begin, got.file_size), (3, Some(5), 2000, 5000));
        assert_eq!(got.data, data);
    }

    #[test]
    fn the_name_may_contain_spaces_and_equals() {
        let enc = encode("My Movie name=1 (2020).mkv", 4, 1, None, 0, b"abcd", 128);
        assert_eq!(decode(&enc).unwrap().name, "My Movie name=1 (2020).mkv");
    }

    #[test]
    fn a_flipped_byte_fails_the_checksum() {
        let mut enc = encode("x", 600, 1, None, 0, &bytes(7, 600), 128);
        let at = enc.iter().position(|&b| b == b'\n').unwrap() + 20;
        enc[at] = enc[at].wrapping_add(1);
        assert!(matches!(decode(&enc), Err(YencError::CrcMismatch | YencError::BadEscape)));
    }

    #[test]
    fn a_missing_checksum_decodes_but_is_not_verified() {
        let body = b"=ybegin line=128 size=3 name=a\r\n\x6b\x6c\x6d\r\n=yend size=3\r\n";
        let got = decode(body).unwrap();
        assert_eq!(got.data, vec![0x6b - 42, 0x6c - 42, 0x6d - 42]);
        assert!(!got.crc_verified);
    }

    #[test]
    fn malformed_articles_are_errors_not_panics() {
        let ok = encode("x", 100, 1, None, 0, &bytes(3, 100), 128);
        assert_eq!(decode(b"").unwrap_err(), YencError::NoBegin);
        assert_eq!(decode(b"hello\r\nworld\r\n").unwrap_err(), YencError::NoBegin);
        // Truncated: no =yend.
        let cut = &ok[..ok.windows(5).rposition(|w| w == b"=yend").unwrap()];
        assert_eq!(decode(cut).unwrap_err(), YencError::NoEnd);
        // Declared size larger than the data.
        let body = b"=ybegin line=128 size=10 name=a\r\nabc\r\n=yend size=10\r\n";
        assert!(matches!(decode(body), Err(YencError::SizeMismatch { got: 3, want: 10 })));
        // More data than declared.
        let body = b"=ybegin line=128 size=2 name=a\r\nabcdef\r\n=yend size=2\r\n";
        assert!(matches!(decode(body), Err(YencError::SizeMismatch { .. })));
        // Lone escape at the end of a line.
        let body = b"=ybegin line=128 size=2 name=a\r\nab=\r\n=yend size=2\r\n";
        assert_eq!(decode(body).unwrap_err(), YencError::BadEscape);
        // Absurd sizes.
        assert!(decode(b"=ybegin line=128 size=0 name=a\r\n=yend size=0\r\n").is_err());
        assert!(decode(b"=ybegin line=128 size=99999999999999 name=a\r\n=yend size=0\r\n").is_err());
        assert!(
            decode(b"=ybegin part=1 total=2 line=128 size=100 name=a\r\n=ypart begin=50 end=10\r\n=yend size=1\r\n")
                .is_err()
        );
        assert!(
            decode(b"=ybegin part=1 total=2 line=128 size=100 name=a\r\n=ypart begin=1 end=101\r\n=yend size=1\r\n")
                .is_err()
        );
        assert!(decode(b"=ybegin part=1 total=2 line=128 size=100 name=a\r\nabc\r\n").is_err());
    }

    #[test]
    fn arbitrary_input_never_panics() {
        for seed in 0..200u64 {
            let mut body = b"=ybegin part=1 total=2 line=128 size=100 name=a\r\n=ypart begin=1 end=50\r\n".to_vec();
            body.extend(bytes(seed, (seed as usize * 13) % 400));
            body.extend_from_slice(b"\r\n=yend size=50 pcrc32=00000000\r\n");
            let _ = decode(&body);
            let _ = decode(&bytes(seed, (seed as usize * 7) % 300));
        }
    }
}
