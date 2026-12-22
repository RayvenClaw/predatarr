//! NZB parsing. An NZB comes from an indexer, so it is untrusted: the size, the element counts
//! and every message id are bounded, DTDs are refused, and a message id may not hold anything
//! that could end an NNTP command line.

use std::collections::HashSet;

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};

/// Largest NZB accepted (bytes).
pub const MAX_NZB_BYTES: usize = 32 << 20;
pub const MAX_FILES: usize = 10_000;
pub const MAX_SEGMENTS: usize = 500_000;
pub const MAX_SEGMENTS_PER_FILE: usize = 100_000;
pub const MAX_ID_LEN: usize = 250;
const MAX_DEPTH: usize = 8;
const MAX_SUBJECT: usize = 1024;
const MAX_GROUPS: usize = 64;
/// An article is at most this many encoded bytes (a normal one is under 1 MiB).
pub const MAX_SEGMENT_BYTES: u64 = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NzbError {
    #[error("NZB is larger than {MAX_NZB_BYTES} bytes")]
    TooLarge,
    #[error("NZB is not valid XML")]
    Invalid,
    #[error("NZB has a DOCTYPE")]
    Doctype,
    #[error("NZB has more than {MAX_FILES} files")]
    TooManyFiles,
    #[error("NZB has more than {MAX_SEGMENTS} segments")]
    TooManySegments,
    #[error("bad segment: {0}")]
    BadSegment(&'static str),
    #[error("NZB has no files")]
    NoFiles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// 1-based position in the file.
    pub number: u32,
    /// Encoded size as posted (not the decoded size).
    pub bytes: u64,
    /// Message id without the angle brackets.
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NzbFile {
    pub subject: String,
    pub poster: String,
    pub groups: Vec<String>,
    /// Sorted by number, no duplicates. Gaps are possible (an article never posted).
    pub segments: Vec<Segment>,
}

impl NzbFile {
    /// The quoted file name of the subject (`... "name.mkv" yEnc (1/90)`), when there is one.
    pub fn name_from_subject(&self) -> Option<&str> {
        let start = self.subject.find('"')?.checked_add(1)?;
        let rest = self.subject.get(start..)?;
        let len = rest.find('"')?;
        let name = rest.get(..len)?.trim();
        (!name.is_empty()).then_some(name)
    }

    /// Segment numbers missing between 1 and the highest one present.
    pub fn missing(&self) -> usize {
        let last = self.segments.last().map_or(0, |s| s.number as usize);
        last.saturating_sub(self.segments.len())
    }

    /// Total encoded bytes of the listed segments.
    pub fn encoded_bytes(&self) -> u64 {
        self.segments.iter().fold(0u64, |a, s| a.saturating_add(s.bytes))
    }
}

/// Most passwords an NZB may offer; each is tried in turn (docs/specs/streaming.md §18).
pub const MAX_PASSWORDS: usize = 8;
/// A password longer than this, or with control characters, is ignored.
pub const MAX_PASSWORD_BYTES: usize = 256;

/// The key to an encrypted archive that the indexer offered (the NZB's `<meta type="password">`, or
/// `{{password}}` at the end of the release title). A secret: `Debug` shows nothing and the bytes are
/// wiped when it is dropped; it is never logged or put in an answer, and stored only sealed: when the
/// user saves the release to the NZB Library, and beside an NZB the manual search kept.
#[derive(Clone)]
pub struct Password(zeroize::Zeroizing<String>);

impl Password {
    /// `None` when empty, too long or holding control characters.
    pub fn new(s: &str) -> Option<Password> {
        let s = s.trim();
        (!s.is_empty() && s.len() <= MAX_PASSWORD_BYTES && !s.chars().any(char::is_control))
            .then(|| Password(zeroize::Zeroizing::new(s.to_owned())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

impl PartialEq for Password {
    fn eq(&self, other: &Self) -> bool {
        crate::hash::ct_eq(self.0.as_bytes(), other.0.as_bytes())
    }
}

impl Eq for Password {}

/// The password after `{{` ... `}}` at the end of a release title (the convention of Usenet
/// downloaders: `Some.Release.2020{{secret}}`), if there is one.
pub fn password_in_title(title: &str) -> Option<Password> {
    let t = title.trim_end();
    let inner = t.strip_suffix("}}")?;
    let start = inner.rfind("{{")?;
    Password::new(inner.get(start.checked_add(2)?..)?)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nzb {
    pub files: Vec<NzbFile>,
    /// Keys the indexer offered for encrypted archives, at most `MAX_PASSWORDS`.
    pub passwords: Vec<Password>,
}

impl Nzb {
    /// An NZB of these files that offers no password.
    pub fn new(files: Vec<NzbFile>) -> Nzb {
        Nzb { files, passwords: Vec::new() }
    }

    /// Adds the key from the release title, unless the NZB offers it or is full.
    pub fn offer_password(&mut self, p: Password) {
        if self.passwords.len() < MAX_PASSWORDS && !self.passwords.contains(&p) {
            self.passwords.push(p);
        }
    }

    /// The message ids of every file but the repair files', which nothing here reads; each id once.
    pub fn article_ids(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.files
            .iter()
            .filter(|f| !f.name_from_subject().is_some_and(|n| n.to_ascii_lowercase().ends_with(".par2")))
            .flat_map(|f| &f.segments)
            .filter(|s| seen.insert(s.id.as_str()))
            .map(|s| s.id.clone())
            .collect()
    }
}

/// A message id is printable ASCII without space, `<` and `>`: nothing in it can end or split an
/// NNTP command.
pub fn valid_message_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_LEN && id.bytes().all(|b| (0x21..=0x7E).contains(&b) && b != b'<' && b != b'>')
}

/// The title without a trailing `{{password}}`, for places that must not hold the key (logs, answers).
pub fn title_without_password(title: &str) -> &str {
    let t = title.trim_end();
    match t.strip_suffix("}}").and_then(|inner| inner.rfind("{{").map(|i| (inner, i))) {
        Some((inner, i)) => inner.get(..i).unwrap_or(t).trim_end(),
        None => title,
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().with_checks(false).take(32).filter_map(Result::ok).find_map(|a| {
        (local(a.key.as_ref()) == key)
            .then(|| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
            .flatten()
    })
}

struct Open {
    file: NzbFile,
}

/// Which element's text is being collected.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Capture {
    Group,
    Segment { number: u32, bytes: u64 },
    Password,
}

/// The position of `needle` in `hay`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// When the oldest file of the NZB was posted, Unix seconds, from the `date` attribute of its `<file>`
/// elements (docs/specs/nzb-library.md, availability). Dates that cannot be right (before 1990 or more
/// than a day ahead of `now`) are ignored, so a bad NZB cannot make an entry look ancient or new.
pub fn oldest_post_date(xml: &[u8], now: i64) -> Option<i64> {
    const FIRST: i64 = 631_152_000;
    let latest = now.saturating_add(86_400);
    let mut oldest: Option<i64> = None;
    let mut rest = xml;
    while let Some(at) = find(rest, b"<file ") {
        let after = rest.get(at.saturating_add(6)..)?;
        let end = find(after, b">").unwrap_or(after.len());
        let tag = after.get(..end)?;
        if let Some(i) = find(tag, b"date=\"")
            && (i == 0 || tag.get(i.saturating_sub(1)).is_some_and(|b| b.is_ascii_whitespace()))
        {
            let digits: Vec<u8> = tag
                .get(i.saturating_add(6)..)
                .unwrap_or_default()
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .copied()
                .collect();
            if let Some(d) = std::str::from_utf8(&digits).ok().and_then(|t| t.parse::<i64>().ok())
                && (FIRST..=latest).contains(&d)
            {
                oldest = Some(oldest.map_or(d, |o| o.min(d)));
            }
        }
        rest = after.get(end..).unwrap_or_default();
    }
    oldest
}

pub fn parse(xml: &[u8]) -> Result<Nzb, NzbError> {
    if xml.len() > MAX_NZB_BYTES {
        return Err(NzbError::TooLarge);
    }
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut files: Vec<NzbFile> = Vec::new();
    let mut passwords: Vec<Password> = Vec::new();
    let mut total_segments = 0usize;
    let mut open: Option<Open> = None;
    let mut capture: Option<Capture> = None;
    let mut text = String::new();
    let mut text_overflow = false;

    loop {
        buf.clear();
        let ev = reader.read_event_into(&mut buf).map_err(|_| NzbError::Invalid)?;
        match ev {
            // Every real NZB starts with the standard newzBin DOCTYPE, which names an external DTD that
            // is never fetched. Only an internal subset (`[ ... ]`) can declare entities, so that is
            // what is refused.
            Event::DocType(d) if d.contains('[') => return Err(NzbError::Doctype),
            Event::DocType(_) => {}
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_start = matches!(ev, Event::Start(_));
                if is_start {
                    depth = depth.saturating_add(1);
                    if depth > MAX_DEPTH {
                        return Err(NzbError::Invalid);
                    }
                }
                match local(e.name().as_ref()) {
                    "file" if open.is_none() => {
                        if files.len() >= MAX_FILES {
                            return Err(NzbError::TooManyFiles);
                        }
                        let mut subject = attr(e, "subject").unwrap_or_default();
                        subject.retain(|c| !c.is_control());
                        subject.truncate(floor_boundary(&subject, MAX_SUBJECT));
                        let mut poster = attr(e, "poster").unwrap_or_default();
                        poster.truncate(floor_boundary(&poster, MAX_SUBJECT));
                        open =
                            Some(Open { file: NzbFile { subject, poster, groups: Vec::new(), segments: Vec::new() } });
                    }
                    "meta"
                        if open.is_none()
                            && is_start
                            && attr(e, "type").is_some_and(|t| t.eq_ignore_ascii_case("password")) =>
                    {
                        capture = Some(Capture::Password);
                        text.clear();
                        text_overflow = false;
                    }
                    "group" if open.is_some() && is_start => {
                        capture = Some(Capture::Group);
                        text.clear();
                        text_overflow = false;
                    }
                    "segment" if open.is_some() => {
                        let number = attr(e, "number")
                            .and_then(|v| v.trim().parse::<u32>().ok())
                            .ok_or(NzbError::BadSegment("number"))?;
                        let bytes = attr(e, "bytes")
                            .and_then(|v| v.trim().parse::<u64>().ok())
                            .ok_or(NzbError::BadSegment("bytes"))?;
                        if number == 0 || number as usize > MAX_SEGMENTS_PER_FILE {
                            return Err(NzbError::BadSegment("number out of range"));
                        }
                        if bytes == 0 || bytes > MAX_SEGMENT_BYTES {
                            return Err(NzbError::BadSegment("bytes out of range"));
                        }
                        if !is_start {
                            return Err(NzbError::BadSegment("empty message id"));
                        }
                        capture = Some(Capture::Segment { number, bytes });
                        text.clear();
                        text_overflow = false;
                    }
                    _ => {}
                }
            }
            Event::Text(t) if capture.is_some() => push_text(&mut text, &mut text_overflow, &t),
            Event::CData(t) if capture.is_some() => push_text(&mut text, &mut text_overflow, &t),
            Event::GeneralRef(r) if capture.is_some() => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    let mut tmp = [0u8; 4];
                    push_text(&mut text, &mut text_overflow, c.encode_utf8(&mut tmp));
                } else if let Some(s) = resolve_predefined_entity(&r) {
                    push_text(&mut text, &mut text_overflow, s);
                } else {
                    // A custom entity cannot be declared (an internal subset is refused), so this is malformed.
                    return Err(NzbError::Invalid);
                }
            }
            Event::End(ref e) => {
                depth = depth.saturating_sub(1);
                match local(e.name().as_ref()) {
                    "group" if capture == Some(Capture::Group) => {
                        capture = None;
                        let g = text.trim();
                        if let Some(o) = open.as_mut()
                            && !g.is_empty()
                            && g.len() <= 256
                            && !text_overflow
                            && o.file.groups.len() < MAX_GROUPS
                        {
                            o.file.groups.push(g.to_owned());
                        }
                    }
                    "meta" if capture == Some(Capture::Password) => {
                        capture = None;
                        if !text_overflow
                            && passwords.len() < MAX_PASSWORDS
                            && let Some(p) = Password::new(&text)
                            && !passwords.contains(&p)
                        {
                            passwords.push(p);
                        }
                    }
                    "segment" => {
                        if let Some(Capture::Segment { number, bytes }) = capture.take() {
                            let id = text.trim();
                            if text_overflow || !valid_message_id(id) {
                                return Err(NzbError::BadSegment("message id"));
                            }
                            total_segments = total_segments.saturating_add(1);
                            if total_segments > MAX_SEGMENTS {
                                return Err(NzbError::TooManySegments);
                            }
                            if let Some(o) = open.as_mut() {
                                if o.file.segments.len() >= MAX_SEGMENTS_PER_FILE {
                                    return Err(NzbError::TooManySegments);
                                }
                                o.file.segments.push(Segment { number, bytes, id: id.to_owned() });
                            }
                        }
                    }
                    "file" => {
                        if let Some(Open { mut file }) = open.take() {
                            file.segments.sort_by_key(|s| s.number);
                            if file.segments.windows(2).any(|w| matches!(w, [a, b] if a.number == b.number)) {
                                return Err(NzbError::BadSegment("duplicate number"));
                            }
                            if !file.segments.is_empty() {
                                files.push(file);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if open.is_some() {
        return Err(NzbError::Invalid);
    }
    if files.is_empty() {
        return Err(NzbError::NoFiles);
    }
    Ok(Nzb { files, passwords })
}

fn push_text(text: &mut String, overflow: &mut bool, s: &str) {
    if text.len().saturating_add(s.len()) > MAX_ID_LEN.saturating_mul(2) {
        *overflow = true;
    } else {
        text.push_str(s);
    }
}

/// The largest index `<= max` that is a char boundary of `s` (or `s.len()` when it is shorter).
fn floor_boundary(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    (0..=max).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    #[test]
    fn the_oldest_post_date_is_read_and_nonsense_is_ignored() {
        let now = 1_800_000_000;
        let nzb = |dates: &[&str]| {
            let files: String = dates
                .iter()
                .map(|d| format!(r#"<file poster="p" date="{d}" subject="s"><segments/></file>"#))
                .collect();
            format!("<nzb>{files}</nzb>").into_bytes()
        };
        assert_eq!(super::oldest_post_date(&nzb(&["1700000000", "1600000000"]), now), Some(1_600_000_000));
        assert_eq!(super::oldest_post_date(&nzb(&["0", "5", "x", "9999999999"]), now), None);
        assert_eq!(super::oldest_post_date(&nzb(&["1", "1700000000"]), now), Some(1_700_000_000));
        assert_eq!(super::oldest_post_date(b"<nzb><file poster=\"p\" xdate=\"1700000000\"></file></nzb>", now), None);
        assert_eq!(super::oldest_post_date(b"", now), None);
        assert_eq!(super::oldest_post_date(b"<file ", now), None);
    }

    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
 <head><meta type="password">secret</meta></head>
 <file poster="p@x" date="1700000000" subject="[1/2] - &quot;Movie.2020.mkv&quot; yEnc (1/3)">
  <groups><group>alt.binaries.movies</group><group>alt.binaries.hdtv</group></groups>
  <segments>
   <segment bytes="700000" number="2">b2@news.example</segment>
   <segment bytes="700000" number="1">b1@news.example</segment>
   <segment bytes="300000" number="3">b3&amp;x@news.example</segment>
  </segments>
 </file>
 <file poster="p@x" date="1700000000" subject="other">
  <groups><group>alt.binaries.movies</group></groups>
  <segments><segment bytes="500" number="1">c1@news.example</segment></segments>
 </file>
</nzb>"#;

    #[test]
    fn control_characters_are_dropped_from_subjects() {
        let xml = r#"<nzb><file subject="a&#10;b&#9;c &quot;n.mkv&quot;"><segments><segment bytes="1" number="1">a@b</segment></segments></file></nzb>"#;
        let nzb = parse(xml.as_bytes()).unwrap();
        assert!(!nzb.files[0].subject.chars().any(char::is_control), "{:?}", nzb.files[0].subject);
    }

    #[test]
    fn parses_files_segments_and_groups() {
        let nzb = parse(SAMPLE.as_bytes()).unwrap();
        assert_eq!(nzb.files.len(), 2);
        let f = &nzb.files[0];
        assert_eq!(f.name_from_subject(), Some("Movie.2020.mkv"));
        assert_eq!(f.groups, vec!["alt.binaries.movies", "alt.binaries.hdtv"]);
        assert_eq!(f.segments.iter().map(|s| s.number).collect::<Vec<_>>(), vec![1, 2, 3], "sorted");
        assert_eq!(f.segments[2].id, "b3&x@news.example", "entities resolve");
        assert_eq!((f.missing(), f.encoded_bytes()), (0, 1_700_000));
        assert_eq!(nzb.files[1].name_from_subject(), None);
    }

    #[test]
    fn a_gap_is_reported_not_rejected() {
        let xml = r#"<nzb><file subject="s"><segments>
            <segment bytes="10" number="1">a@b</segment><segment bytes="10" number="4">d@b</segment>
            </segments></file></nzb>"#;
        assert_eq!(parse(xml.as_bytes()).unwrap().files[0].missing(), 2);
    }

    #[test]
    fn rejects_hostile_or_broken_input() {
        let bad = |xml: &str| parse(xml.as_bytes()).unwrap_err();
        let seg = |attrs: &str, id: &str| {
            format!(r#"<nzb><file subject="s"><segments><segment {attrs}>{id}</segment></segments></file></nzb>"#)
        };
        assert_eq!(bad(r#"<!DOCTYPE nzb [<!ENTITY a "b">]><nzb/>"#), NzbError::Doctype);
        assert_eq!(bad("<nzb></nzb>"), NzbError::NoFiles);
        assert_eq!(bad("not xml <<"), NzbError::Invalid);
        assert_eq!(bad(&seg(r#"bytes="1" number="0""#, "a@b")), NzbError::BadSegment("number out of range"));
        assert_eq!(bad(&seg(r#"bytes="0" number="1""#, "a@b")), NzbError::BadSegment("bytes out of range"));
        assert_eq!(bad(&seg(r#"bytes="x" number="1""#, "a@b")), NzbError::BadSegment("bytes"));
        assert_eq!(bad(&seg(r#"bytes="1" number="1""#, "")), NzbError::BadSegment("message id"));
        assert_eq!(bad(&seg(r#"bytes="1" number="1""#, "a b@c")), NzbError::BadSegment("message id"));
        assert_eq!(bad(&seg(r#"bytes="1" number="1""#, "a@b&#13;&#10;QUIT")), NzbError::BadSegment("message id"));
        assert_eq!(bad(&seg(r#"bytes="1" number="1""#, "&lt;a@b&gt;")), NzbError::BadSegment("message id"));
        assert_eq!(bad(&seg(r#"bytes="1" number="1""#, &"x".repeat(251))), NzbError::BadSegment("message id"));
        let dup = r#"<nzb><file subject="s"><segments><segment bytes="1" number="1">a@b</segment><segment bytes="1" number="1">c@d</segment></segments></file></nzb>"#;
        assert_eq!(bad(dup), NzbError::BadSegment("duplicate number"));
        assert_eq!(bad(&"<a>".repeat(20)), NzbError::Invalid);
        assert_eq!(parse(&vec![b' '; MAX_NZB_BYTES + 1]).unwrap_err(), NzbError::TooLarge);
    }

    #[test]
    fn the_standard_nzb_header_is_accepted_but_an_internal_subset_is_not() {
        let real = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE nzb PUBLIC \"-//newzBin//DTD NZB 1.1//EN\" \"http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd\">\n<nzb xmlns=\"http://www.newzbin.com/DTD/2003/nzb\"><file poster=\"p\" date=\"1\" subject=\"s\"><groups><group>alt.binaries.x</group></groups><segments><segment bytes=\"5\" number=\"1\">a@b</segment></segments></file></nzb>";
        let nzb = parse(real.as_bytes()).unwrap();
        assert_eq!(nzb.files[0].segments[0].id, "a@b");
        let system = real.replace(
            "PUBLIC \"-//newzBin//DTD NZB 1.1//EN\" \"http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd\"",
            "SYSTEM \"nzb.dtd\"",
        );
        assert!(parse(system.as_bytes()).is_ok());
        // An entity declared in an internal subset is refused, whatever else the header says.
        let evil = real.replace("nzb-1.1.dtd\">", "nzb-1.1.dtd\" [<!ENTITY x \"y\">]>");
        assert_eq!(parse(evil.as_bytes()).unwrap_err(), NzbError::Doctype);
        // A custom entity used without a declaration is malformed, not expanded.
        let undeclared = real.replace("a@b", "a&x;@b");
        assert_eq!(parse(undeclared.as_bytes()).unwrap_err(), NzbError::Invalid);
    }

    #[test]
    fn too_many_files_are_refused() {
        let mut xml = String::from("<nzb>");
        for i in 0..=MAX_FILES {
            xml.push_str(&format!(
                r#"<file subject="s"><segments><segment bytes="1" number="1">{i}@b</segment></segments></file>"#
            ));
        }
        xml.push_str("</nzb>");
        assert_eq!(parse(xml.as_bytes()).unwrap_err(), NzbError::TooManyFiles);
    }

    #[test]
    fn message_id_check() {
        assert!(valid_message_id("part1of9.abc123@news.example"));
        for bad in ["", "a b", "a\r\nb", "<a@b>", "ä@b", "a\x7f"] {
            assert!(!valid_message_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        for n in 0..300usize {
            let junk: Vec<u8> = (0..n).map(|i| (i.wrapping_mul(31).wrapping_add(n) % 251) as u8).collect();
            let _ = parse(&junk);
        }
    }

    fn one_file(head: &str) -> String {
        format!(
            r#"<?xml version="1.0"?><nzb>{head}<file poster="p" subject="&quot;a.rar&quot; yEnc (1/1)"><segments><segment bytes="5" number="1">a@b</segment></segments></file></nzb>"#
        )
    }

    #[test]
    fn the_password_the_indexer_offers_is_read_from_the_head() {
        let nzb = parse(
            one_file(r#"<head><meta type="title">Film</meta><meta type="password"> s3cret </meta></head>"#).as_bytes(),
        )
        .unwrap();
        assert_eq!(nzb.passwords, vec![Password::new("s3cret").unwrap()]);
        // No head, no password.
        assert!(parse(one_file("").as_bytes()).unwrap().passwords.is_empty());
    }

    #[test]
    fn passwords_are_bounded_deduplicated_and_cleaned() {
        let many: String = (0..20).map(|i| format!(r#"<meta type="password">p{i}</meta>"#)).collect();
        let nzb = parse(one_file(&format!("<head>{many}<meta type=\"password\">p3</meta></head>")).as_bytes()).unwrap();
        assert_eq!(nzb.passwords.len(), MAX_PASSWORDS);
        let long = "x".repeat(MAX_PASSWORD_BYTES + 1);
        let head = format!(
            r#"<head><meta type="password">{long}</meta><meta type="password">a&#10;b</meta><meta type="password">  </meta><meta type="Password">ok</meta><meta type="other">no</meta></head>"#
        );
        let nzb = parse(one_file(&head).as_bytes()).unwrap();
        assert_eq!(
            nzb.passwords,
            vec![Password::new("ok").unwrap()],
            "too long, a control character, blank and other meta types are dropped"
        );
    }

    #[test]
    fn a_password_never_shows_in_debug_output() {
        let nzb = parse(one_file(r#"<head><meta type="password">hunter2-secret</meta></head>"#).as_bytes()).unwrap();
        assert!(!format!("{nzb:?}").contains("hunter2"), "{nzb:?}");
    }

    #[test]
    fn a_password_can_end_the_release_title() {
        assert_eq!(password_in_title("Some.Film.2020.1080p{{pa55}}"), Password::new("pa55"));
        assert_eq!(password_in_title("Some.Film {{a}} {{b c}}  "), Password::new("b c"));
        assert_eq!(password_in_title("Some.Film.2020"), None);
        assert_eq!(password_in_title("Film{{}}"), None);
        assert_eq!(password_in_title("Film}}x{{"), None);
        assert_eq!(title_without_password("Some.Film.2020{{pa55}}"), "Some.Film.2020");
        assert_eq!(title_without_password("Some.Film.2020"), "Some.Film.2020");
        assert_eq!(title_without_password("Film {{a}} {{b}} "), "Film {{a}}");
    }
}
