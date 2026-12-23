//! Subtitle files that sit in a release or are uploaded by the viewer (docs/specs/streaming.md §38):
//! `.srt`, `.vtt`, `.ass` and `.ssa` become cue lists, then WebVTT documents per video segment. The
//! text is untrusted, so it passes the same cleaning as a Matroska text track: three tags survive,
//! styling, positions and drawings do not.
#![forbid(unsafe_code)]

use super::vtt;

/// A subtitle file larger than this is not read (real ones are well under 300 KiB).
pub const MAX_FILE: u64 = 2 << 20;
/// Cues kept from one file.
pub const MAX_CUES: usize = 50_000;
/// A cue is at most this long once cleaned; the rest is cut.
const MAX_CUE_TEXT: usize = 4_096;
/// Times beyond this are a typo, not a film (99 hours).
const MAX_MS: u64 = 99 * 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubFormat {
    Srt,
    Vtt,
    Ass,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SubError {
    #[error("the file is larger than the limit")]
    TooLarge,
    #[error("the file holds no subtitles")]
    NoCues,
    #[error("not a subtitle format this player reads")]
    Format,
}

/// One cue on the file's own timeline, text already made safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// The format a file name says. `.sub`, `.idx` and `.sup` are pictures or need a decoder of their
/// own, so they are not offered.
pub fn format_of_name(name: &str) -> Option<SubFormat> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "srt" => Some(SubFormat::Srt),
        "vtt" => Some(SubFormat::Vtt),
        "ass" | "ssa" => Some(SubFormat::Ass),
        _ => None,
    }
}

/// The text of a subtitle file: a byte order mark decides UTF-8 or UTF-16; without one, valid UTF-8
/// is taken as it is and anything else is read as Windows-1252 (what SRT files from before UTF-8
/// mostly are), so no byte is lost.
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let utf16 = |rest: &[u8], big: bool| {
        let units =
            rest.as_chunks::<2>().0.iter().map(|c| if big { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) });
        char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect::<String>()
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, false);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, true);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| cp1252(b)).collect(),
    }
}

/// Windows-1252: Latin-1 but for 0x80..=0x9F.
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{FFFD}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}',
        '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{FFFD}', '\u{017D}', '\u{FFFD}', '\u{FFFD}', '\u{2018}',
        '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}',
        '\u{203A}', '\u{0153}', '\u{FFFD}', '\u{017E}', '\u{0178}',
    ];
    match b {
        0x80..=0x9F => HIGH.get(usize::from(b).saturating_sub(0x80)).copied().unwrap_or('\u{FFFD}'),
        _ => char::from(b),
    }
}

/// An uploaded file's cues and what its name says. The name picks the format; a name that lies or has
/// no extension is looked at (`WEBVTT` header, `[Script Info]`, a timing line).
pub fn parse_upload(name: &str, bytes: &[u8]) -> Result<(Vec<SideCue>, Guess), SubError> {
    if bytes.len() as u64 > MAX_FILE {
        return Err(SubError::TooLarge);
    }
    let format = match format_of_name(name) {
        Some(f) => f,
        None => sniff(&decode(bytes)).ok_or(SubError::Format)?,
    };
    let cues = parse(bytes, format)?;
    Ok((cues, guess(name, None)))
}

/// A stored file, whose name is gone: its first lines say what it is. An upload is read by its
/// name, so a kept file whose first lines say nothing (a long comment before the first cue) is
/// read as each format in turn: refusing it here would hide it while it still takes a slot.
pub fn parse_any(bytes: &[u8]) -> Result<Vec<SideCue>, SubError> {
    match sniff(&decode(bytes)) {
        Some(format) => parse(bytes, format),
        None => parse(bytes, SubFormat::Srt).or_else(|_| parse(bytes, SubFormat::Ass)),
    }
}

/// Which format a file is by its first lines, for an upload whose name lies or is missing.
pub fn sniff(text: &str) -> Option<SubFormat> {
    let head: String = text.chars().take(4096).collect();
    let first = head.trim_start_matches('\u{FEFF}').trim_start();
    if first.starts_with("WEBVTT") {
        Some(SubFormat::Vtt)
    } else if head.contains("[Script Info]") || head.contains("[Events]") {
        Some(SubFormat::Ass)
    } else if head.contains("-->") {
        Some(SubFormat::Srt)
    } else {
        None
    }
}

/// Parses `bytes` as `format`. Cues without a text or a positive length are dropped; the rest is
/// sorted by start.
pub fn parse(bytes: &[u8], format: SubFormat) -> Result<Vec<SideCue>, SubError> {
    if bytes.len() as u64 > MAX_FILE {
        return Err(SubError::TooLarge);
    }
    let text = decode(bytes);
    let mut cues = match format {
        SubFormat::Srt | SubFormat::Vtt => parse_blocks(&text, format),
        SubFormat::Ass => parse_ass(&text),
    };
    cues.retain(|c| c.end_ms > c.start_ms);
    cues.sort_by_key(|c| (c.start_ms, c.end_ms));
    cues.truncate(MAX_CUES);
    if cues.is_empty() { Err(SubError::NoCues) } else { Ok(cues) }
}

fn clip(mut text: String) -> String {
    if text.len() > MAX_CUE_TEXT {
        let mut end = MAX_CUE_TEXT;
        while !text.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        text.truncate(end);
    }
    text
}

/// `H:MM:SS,mmm`, `HH:MM:SS.mmm` or `MM:SS.mmm`; one to three digits of fraction.
fn time_ms(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let (clock, frac) = match raw.split_once([',', '.']) {
        Some((c, f)) => (c, f),
        None => (raw, "0"),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let num = |s: &str| {
        (!s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] => (num(h)?, num(m)?, num(s)?),
        [m, s] => (0, num(m)?, num(s)?),
        _ => return None,
    };
    if frac.is_empty() || frac.len() > 9 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // "5" is 500 ms, "05" is 50 ms: the digits are a decimal fraction.
    let digits: String = frac.chars().chain(std::iter::repeat('0')).take(3).collect();
    let ms: u64 = digits.parse().ok()?;
    let total = h
        .saturating_mul(3_600_000)
        .saturating_add(m.saturating_mul(60_000))
        .saturating_add(s.saturating_mul(1000))
        .saturating_add(ms);
    (total <= MAX_MS).then_some(total)
}

/// The two times of a timing line (`00:00:01,000 --> 00:00:02,500 align:start`).
fn timing(line: &str) -> Option<(u64, u64)> {
    let (a, b) = line.split_once("-->")?;
    // Cue settings (`align:start`, `X1:100`) follow the end time after a space.
    let end = b.split_whitespace().next()?;
    Some((time_ms(a)?, time_ms(end)?))
}

/// SRT and WebVTT: blocks of lines between blank lines; the line holding `-->` carries the times and
/// the lines after it are the text. Blocks without `-->` (the WEBVTT header, NOTE, STYLE, REGION, a
/// bare number) say nothing here.
fn parse_blocks(text: &str, format: SubFormat) -> Vec<SideCue> {
    let mut cues = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((start_ms, end_ms)) = timing(line.trim_start_matches('\u{FEFF}')) else { continue };
        let mut body = String::new();
        while let Some(next) = lines.peek() {
            if next.trim().is_empty() || timing(next).is_some() {
                break;
            }
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(next);
            lines.next();
        }
        let cleaned = match format {
            SubFormat::Vtt => vtt::vtt_cue(&body),
            _ => vtt::srt_cue(&body),
        };
        if let Some(text) = cleaned {
            cues.push(SideCue { start_ms, end_ms, text: clip(text) });
        }
        if cues.len() >= MAX_CUES.saturating_mul(2) {
            break;
        }
    }
    cues
}

/// ASS/SSA: the `[Events]` section's `Format:` line names the fields, `Dialogue:` lines hold them,
/// the last one (Text) may contain commas. Styles are never read: nothing of the file's looks reaches
/// the viewer.
fn parse_ass(text: &str) -> Vec<SideCue> {
    let mut in_events = false;
    // Where a `Dialogue:` line holds its start, end and text, and how many fields it has. Looked up once
    // per `Format:` line: per dialogue line, a file of many fields and lines cost their product.
    let mut fields: Option<(usize, usize, usize, usize)> = None;
    let mut cues = Vec::new();
    for line in text.lines() {
        let line = line.trim_start_matches('\u{FEFF}').trim();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Format:") {
            let at = |name: &str| rest.split(',').position(|f| f.trim().eq_ignore_ascii_case(name));
            fields = at("start").zip(at("end")).zip(at("text")).map(|((s, e), t)| (s, e, t, rest.split(',').count()));
            continue;
        }
        let Some(rest) = line.strip_prefix("Dialogue:") else { continue };
        let Some((si, ei, ti, count)) = fields else { continue };
        let parts: Vec<&str> = rest.splitn(count, ',').collect();
        let (Some(start), Some(end), Some(body)) = (parts.get(si), parts.get(ei), parts.get(ti)) else { continue };
        let (Some(start_ms), Some(end_ms)) = (time_ms(start), time_ms(end)) else { continue };
        if let Some(text) = vtt::ass_cue(body) {
            cues.push(SideCue { start_ms, end_ms, text: clip(text) });
        }
        if cues.len() >= MAX_CUES.saturating_mul(2) {
            break;
        }
    }
    cues
}

/// The WebVTT document of the cues that start in `from_ms..to_ms` of the file's own time (the last
/// segment passes `u64::MAX`; the first passes 0 as `from_ms`). `offset_ms` moves what is written
/// onto the shifted video timeline.
pub fn to_webvtt(cues: &[SideCue], from_ms: u64, to_ms: u64, offset_ms: u64) -> String {
    let mut out = String::from(vtt::EMPTY);
    // Sorted by start: binary search for the first cue of the range.
    let first = cues.partition_point(|c| c.start_ms < from_ms);
    for c in cues.iter().skip(first) {
        if c.start_ms >= to_ms {
            break;
        }
        let (start, end) = (c.start_ms.saturating_add(offset_ms), c.end_ms.saturating_add(offset_ms));
        out.push_str(&format!("{} --> {}\n{}\n\n", vtt::stamp(start), vtt::stamp(end), c.text));
        if out.len() > vtt::MAX_OUTPUT {
            break;
        }
    }
    out
}

/// A language, a display name and the flags a subtitle file's name gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guess {
    /// ISO 639-2/T code, or `und`.
    pub language: String,
    pub forced: bool,
    pub sdh: bool,
}

/// The language a file name says: `Movie.de.srt`, `2_English.srt`, `German.forced.srt`. Words of
/// four letters or more ("English") count anywhere; two and three letter codes only as a segment of
/// their own after the first, so a title word ("It", "No") is not taken for Italian or Norwegian.
pub fn guess(path: &str, video_stem: Option<&str>) -> Guess {
    if let Some(s) = crate::lang::parse_subtitle_filename(path, video_stem, &[])
        && let Some(l) = s.lang
    {
        return Guess { language: l.as_str().to_owned(), forced: s.forced, sdh: s.sdh };
    }
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    let words: Vec<String> =
        stem.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).map(str::to_owned).collect();
    let lower: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
    let forced = lower.iter().any(|w| w == "forced" || w == "foreign");
    let sdh = lower.iter().any(|w| matches!(w.as_str(), "sdh" | "cc" | "hoh"));
    let language = words
        .iter()
        .filter(|w| w.chars().count() >= 4)
        .find_map(|w| crate::lang::Lang::parse(w))
        .or_else(|| {
            // A last short segment after a separator: `movie_de`, `movie-fr`.
            let last = words.last().filter(|_| words.len() > 1)?;
            (last.chars().count() <= 3).then(|| crate::lang::Lang::parse(last)).flatten()
        })
        .map_or_else(|| "und".to_owned(), |l| l.as_str().to_owned());
    Guess { language, forced, sdh }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_file_is_read_even_when_its_first_lines_say_nothing() {
        let note = "x".repeat(5000);
        let srt = format!("{note}\n\n1\n00:00:01,000 --> 00:00:02,000\nHello\n");
        assert_eq!(sniff(&srt), None);
        assert_eq!(parse_any(srt.as_bytes()).unwrap()[0].text, "Hello");
        let ass = format!(
            "; {note}\n[Events]\nFormat: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,Hi\n"
        );
        assert_eq!(parse_any(ass.as_bytes()).unwrap()[0].text, "Hi");
        assert!(matches!(parse_any(note.as_bytes()), Err(SubError::NoCues)));
    }

    #[test]
    fn srt_cues_are_read_cleaned_and_sorted() {
        let src = "\u{FEFF}1\r\n00:00:02,500 --> 00:00:04,000\r\n<font color=\"red\">Hello</font> <i>there</i>\r\n{\\an8}Top\r\n\r\n2\r\n00:00:01,0 --> 00:00:02,0\r\nFirst & <script>x</script>\r\n\r\n3\r\n00:00:05,000 --> 00:00:05,000\r\nzero length\r\n";
        let cues = parse(src.as_bytes(), SubFormat::Srt).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start_ms, 1000);
        assert_eq!(cues[0].text, "First &amp; &lt;script&gt;x&lt;/script&gt;");
        assert_eq!(cues[1], SideCue { start_ms: 2500, end_ms: 4000, text: "Hello <i>there</i>\nTop".into() });
    }

    #[test]
    fn a_cue_cannot_end_its_timing_line_or_smuggle_tags() {
        let src = "1\n00:00:01,000 --> 00:00:02,000\na --> b <c.evil>x</c> <v Bob>y\n\n2\n00:00:03,000 --> 00:00:04,000\nok\n";
        let cues = parse(src.as_bytes(), SubFormat::Srt).unwrap();
        assert_eq!(cues.len(), 2);
        assert!(!cues[0].text.contains("-->"), "{}", cues[0].text);
        assert!(!cues[0].text.contains('<'), "{}", cues[0].text);
        assert_eq!(cues[0].text, "a --&gt; b x y");
    }

    #[test]
    fn vtt_skips_header_notes_and_style_and_keeps_text() {
        let src = "WEBVTT - title\n\nSTYLE\n::cue { color: red }\n\nNOTE a comment\n\nintro\n00:01.000 --> 00:03.500 align:start position:10%\nLine <00:02.000>one\nLine two\n\n01:00:00.000 --> 01:00:01.000\nlate\n";
        let cues = parse(src.as_bytes(), SubFormat::Vtt).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1000, 3500));
        assert!(
            cues[0].text.contains("Line &lt;00:02.000&gt;one") || cues[0].text.contains("Line one"),
            "{}",
            cues[0].text
        );
        assert_eq!(cues[1].start_ms, 3_600_000);
    }

    #[test]
    fn ass_reads_the_fields_the_format_line_names_and_drops_styling() {
        let src = "[Script Info]\nTitle: x\n\n[V4+ Styles]\nStyle: Default,Arial,20\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,{\\an8\\i1}Hi, there\\Nfriend{\\p1}m 0 0 l 5 5{\\p0}\nComment: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,not shown\nDialogue: 0,0:00:07.00,0:00:06.00,Default,,0,0,0,,backwards\n";
        let cues = parse(src.as_bytes(), SubFormat::Ass).unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0], SideCue { start_ms: 1000, end_ms: 3500, text: "Hi, there\nfriend".into() });
    }

    #[test]
    fn decoding_handles_bom_utf16_and_cp1252() {
        assert_eq!(decode(&[0xEF, 0xBB, 0xBF, b'a']), "a");
        assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
        assert_eq!(decode(b"caf\xe9 \x80"), "caf\u{e9} \u{20ac}");
        assert_eq!(decode("grüße".as_bytes()), "grüße");
    }

    /// The fields are looked up once per `Format:` line, however many it names and lines follow.
    #[test]
    fn a_format_line_of_many_fields_costs_one_pass() {
        let began = std::time::Instant::now();
        let ass =
            format!("[Events]\nFormat: {}Start,End,Text\n{}", "x,".repeat(400_000), "Dialogue: a\n".repeat(90_000));
        assert_eq!(parse(ass.as_bytes(), SubFormat::Ass), Err(SubError::NoCues));
        assert!(began.elapsed() < std::time::Duration::from_secs(10), "{:?}", began.elapsed());
    }

    #[test]
    fn limits_and_garbage_are_refused_without_panicking() {
        assert_eq!(parse(&vec![b'a'; (MAX_FILE + 1) as usize], SubFormat::Srt), Err(SubError::TooLarge));
        assert_eq!(parse(b"nothing here", SubFormat::Srt), Err(SubError::NoCues));
        assert_eq!(parse(b"\x00\xff\xfe-->", SubFormat::Vtt), Err(SubError::NoCues));
        assert!(time_ms("999:00:00,000").is_none(), "a 999 hour film is a typo");
        assert_eq!(time_ms("00:00:01,5"), Some(1500));
        assert_eq!(time_ms("1:02:03.04"), Some(3_723_040));
        let mut many = String::new();
        for i in 0..(MAX_CUES + 10) {
            many.push_str(&format!("{i}\n00:00:01,000 --> 00:00:02,000\nx\n\n"));
        }
        assert_eq!(parse(many.as_bytes(), SubFormat::Srt).map(|c| c.len()), Ok(MAX_CUES));
    }

    #[test]
    fn a_segment_takes_the_cues_that_start_in_it() {
        let cues: Vec<SideCue> = [(500, 900), (4000, 5000), (9000, 9500)]
            .iter()
            .map(|&(s, e)| SideCue { start_ms: s, end_ms: e, text: format!("c{s}") })
            .collect();
        let a = to_webvtt(&cues, 0, 4000, 0);
        assert!(a.contains("c500") && !a.contains("c4000"), "{a}");
        let b = to_webvtt(&cues, 4000, u64::MAX, 0);
        assert!(b.contains("c4000") && b.contains("c9000") && !b.contains("c500"), "{b}");
        let shifted = to_webvtt(&cues, 4000, 8000, 3600);
        assert!(shifted.contains("00:00:07.600 --> 00:00:08.600"), "{shifted}");
        assert!(a.starts_with("WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n"));
    }

    #[test]
    fn names_give_languages_and_flags() {
        let g = |p: &str| guess(p, None);
        assert_eq!(g("Subs/2_English.srt").language, "eng");
        assert_eq!(g("Subs/German.forced.srt"), Guess { language: "deu".into(), forced: true, sdh: false });
        assert_eq!(g("Show.S01E01.1080p.fr.srt").language, "fra");
        assert_eq!(g("Movie_de.srt").language, "deu");
        assert_eq!(g("It.Follows.2014.srt").language, "und", "a title word is no language");
        assert!(g("Subs/3_Spanish.SDH.srt").sdh);
        assert_eq!(guess("Movie (2020)/Movie (2020).pt.srt", Some("Movie (2020)")).language, "por");
        assert_eq!(g("whatever.srt").language, "und");
    }

    #[test]
    fn extensions_and_sniffing() {
        assert_eq!(format_of_name("a/b.SRT"), Some(SubFormat::Srt));
        assert_eq!(format_of_name("b.ssa"), Some(SubFormat::Ass));
        assert_eq!(format_of_name("b.sub"), None);
        assert_eq!(format_of_name("b.idx"), None);
        assert_eq!(sniff("WEBVTT\n"), Some(SubFormat::Vtt));
        assert_eq!(sniff("[Script Info]\n"), Some(SubFormat::Ass));
        assert_eq!(sniff("1\n00:00:01,000 --> 00:00:02,000\nx"), Some(SubFormat::Srt));
        assert_eq!(sniff("hello"), None);
    }
}
