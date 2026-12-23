//! Matroska text tracks to WebVTT documents, one per video segment (docs/specs/streaming.md §10).
//! Subtitle text comes from the uploader, so only a few formatting tags survive and everything else
//! is escaped.

use std::io::Read;

use bytes::Bytes;
use flate2::read::ZlibDecoder;

use super::blocks::Frame;
use super::mkv::{Track, TrackKind};

pub const MAX_CUES: usize = 100_000;
pub const MAX_OUTPUT: usize = 4 << 20;
/// Text bytes a session keeps; past this they are dropped and read again when asked for.
pub const MAX_TEXT: usize = 16 << 20;
/// One block's text once inflated: a few kilobytes of file must not become gigabytes.
const MAX_BLOCK: u64 = 1 << 20;
/// Cue times are on the fMP4 timeline, which is what time 0 of the map means to a player.
const HEADER: &str = "WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n\n";
/// A document without cues, for a segment whose text could not be had in time.
pub const EMPTY: &str = HEADER;
/// Tags subtitle files use that WebVTT should not show as text.
const DROPPED_TAGS: [&str; 12] = ["font", "c", "v", "s", "span", "ruby", "rt", "lang", "br", "i", "b", "u"];
/// Longest tag removed, attributes included.
const MAX_TAG: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VttError {
    #[error("codec {0} is not a text subtitle format")]
    NotText(String),
    #[error("subtitles are larger than the limit")]
    TooLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    /// Plain text, SRT style.
    Plain,
    /// Already WebVTT cue text.
    WebVtt,
    /// ASS/SSA dialogue line; the text is the last of nine fields.
    Ass,
}

fn format_of(codec_id: &str) -> Option<Format> {
    match codec_id {
        "S_TEXT/UTF8" | "S_TEXT/ASCII" => Some(Format::Plain),
        "S_TEXT/WEBVTT" | "D_WEBVTT/SUBTITLES" => Some(Format::WebVtt),
        "S_TEXT/ASS" | "S_TEXT/SSA" => Some(Format::Ass),
        _ => None,
    }
}

/// Whether the track is a text track this module converts.
pub fn is_supported(t: &Track) -> bool {
    t.kind == TrackKind::Text && t.unsupported.is_none() && format_of(&t.codec_id).is_some()
}

/// The text of one block as its own bytes, so it does not keep the whole cluster (video included)
/// alive. `None` if a compressed block is damaged or inflates past [`MAX_BLOCK`].
pub fn block_text(track: &Track, data: &Bytes) -> Option<Bytes> {
    if !track.zlib {
        return Some(Bytes::copy_from_slice(data));
    }
    let mut out = Vec::new();
    ZlibDecoder::new(data.as_ref()).take(MAX_BLOCK.saturating_add(1)).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= MAX_BLOCK).then(|| Bytes::from(out))
}

/// `HH:MM:SS.mmm`.
fn timestamp(ms: u64) -> String {
    let total_s = ms.checked_div(1000).unwrap_or(0);
    let milli = ms.checked_rem(1000).unwrap_or(0);
    let h = total_s.checked_div(3600).unwrap_or(0);
    let m = total_s.checked_rem(3600).and_then(|r| r.checked_div(60)).unwrap_or(0);
    let s = total_s.checked_rem(60).unwrap_or(0);
    format!("{h:02}:{m:02}:{s:02}.{milli:03}")
}

fn units_to_ms(units: u64, scale: u64) -> u64 {
    let ns = u128::from(units).saturating_mul(u128::from(scale));
    u64::try_from(ns.checked_div(1_000_000).unwrap_or(0)).unwrap_or(u64::MAX)
}

/// The cue text of one block, made safe for a WebVTT cue payload. `None` if nothing is left.
fn clean(payload: &[u8], format: Format) -> Option<String> {
    let raw = String::from_utf8_lossy(payload);
    let text = match format {
        Format::Ass => {
            // ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text: the text may hold commas.
            let body = raw.splitn(9, ',').nth(8)?;
            ass_text(body).replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ")
        }
        // SRT files borrow ASS's position codes, as in `{\an8}`.
        Format::Plain => srt_text(&raw),
        Format::WebVtt => raw.into_owned(),
    };
    finish(&text)
}

/// Lines of cue text, escaped and trimmed; `None` if nothing is left.
fn finish(text: &str) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let esc = escape_line(line);
        let esc = esc.trim();
        if !esc.is_empty() {
            lines.push(esc.to_owned());
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The cue text of a subtitle file's SRT block (docs/specs/streaming.md §38), made safe like a block's.
pub(super) fn srt_cue(raw: &str) -> Option<String> {
    finish(&srt_text(raw))
}

/// The cue text of a subtitle file's WebVTT cue payload.
pub(super) fn vtt_cue(raw: &str) -> Option<String> {
    finish(raw)
}

/// The cue text of an ASS/SSA `Dialogue:` line's last field.
pub(super) fn ass_cue(body: &str) -> Option<String> {
    finish(&ass_text(body).replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " "))
}

/// `HH:MM:SS.mmm`, for the other subtitle modules.
pub(super) fn stamp(ms: u64) -> String {
    timestamp(ms)
}

/// An ASS line without its override blocks, and without what they switch to drawing: the text
/// between `\p1` and `\p0` is vector commands, not words.
fn ass_text(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    let mut drawing = false;
    while let Some((before, block)) = rest.split_once('{') {
        if !drawing {
            out.push_str(before);
        }
        // An override block that never ends hides the rest of the line in ASS too.
        let Some((codes, after)) = block.split_once('}') else { return out };
        for (at, _) in codes.match_indices("\\p") {
            if let Some(level) =
                codes.get(at.saturating_add(2)..).and_then(|s| s.chars().next()).filter(char::is_ascii_digit)
            {
                drawing = level != '0';
            }
        }
        rest = after;
    }
    if !drawing {
        out.push_str(rest);
    }
    out
}

/// SRT text without `{\...}` codes; other braces are the subtitle's own.
fn srt_text(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some((before, after)) = rest.split_once("{\\") {
        out.push_str(before);
        let Some((_, tail)) = after.split_once('}') else {
            out.push_str("{\\");
            out.push_str(after);
            return out;
        };
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// The length of a tag at the start of `text` that is removed instead of shown, if there is one.
fn dropped_tag(text: &str) -> Option<usize> {
    let name = text.strip_prefix("</").or_else(|| text.strip_prefix('<'))?;
    let known = DROPPED_TAGS.iter().find(|t| {
        name.get(..t.len()).is_some_and(|h| h.eq_ignore_ascii_case(t))
            && name.get(t.len()..).and_then(|s| s.chars().next()).is_some_and(|c| !c.is_ascii_alphanumeric())
    });
    known?;
    // No further than a tag may be long: looked for in the whole rest, tags without an end cost the square
    // of the text.
    text.bytes().take(MAX_TAG).position(|b| b == b'>').map(|end| end.saturating_add(1))
}

/// Escapes one line, keeping `<i> <b> <u>` and their closing tags and the entities VTT defines.
fn escape_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let tail = rest.get(c.len_utf8()..).unwrap_or_default();
        match c {
            '<' => {
                let tag = ["<i>", "</i>", "<b>", "</b>", "<u>", "</u>"]
                    .into_iter()
                    .find(|t| rest.get(..t.len()).is_some_and(|h| h.eq_ignore_ascii_case(t)));
                if let Some(t) = tag {
                    out.push_str(&t.to_ascii_lowercase());
                    rest = rest.get(t.len()..).unwrap_or_default();
                    continue;
                }
                if let Some(len) = dropped_tag(rest) {
                    rest = rest.get(len..).unwrap_or_default();
                    continue;
                }
                out.push_str("&lt;");
            }
            '>' => out.push_str("&gt;"),
            '&' => {
                let entity =
                    ["&amp;", "&lt;", "&gt;", "&nbsp;", "&lrm;", "&rlm;"].into_iter().find(|e| rest.starts_with(e));
                if let Some(e) = entity {
                    out.push_str(e);
                    rest = rest.get(e.len()..).unwrap_or_default();
                    continue;
                }
                out.push_str("&amp;");
            }
            c if c.is_control() && c != '\t' => {}
            c => out.push(c),
        }
        rest = tail;
    }
    out
}

/// `frames` as a WebVTT document. `offset_ms` is added to every time (the video timeline's shift).
pub fn to_webvtt(frames: &[Frame], track: &Track, timecode_scale: u64, offset_ms: u64) -> Result<String, VttError> {
    let format = format_of(&track.codec_id).ok_or_else(|| VttError::NotText(track.codec_id.clone()))?;
    let mut cues: Vec<(u64, u64, String)> = Vec::new();
    for f in frames {
        let Some(dur) = f.duration.filter(|d| *d > 0) else { continue };
        let Ok(start_units) = u64::try_from(f.time) else { continue };
        let Some(text) = clean(&f.data, format) else { continue };
        let start = units_to_ms(start_units, timecode_scale).saturating_add(offset_ms);
        let end = units_to_ms(start_units.saturating_add(dur), timecode_scale).saturating_add(offset_ms);
        if end <= start {
            continue;
        }
        if cues.len() >= MAX_CUES {
            return Err(VttError::TooLarge);
        }
        cues.push((start, end, text));
    }
    cues.sort_by_key(|c| (c.0, c.1));
    let mut out = String::from(HEADER);
    for (start, end, text) in cues {
        out.push_str(&format!("{} --> {}\n{text}\n\n", timestamp(start), timestamp(end)));
        if out.len() > MAX_OUTPUT {
            return Err(VttError::TooLarge);
        }
    }
    Ok(out)
}

/// Convenience for callers holding a cluster-less `Bytes` payload.
pub fn frame(track: u64, time: i64, duration: Option<u64>, data: &[u8]) -> Frame {
    Frame { track, time, keyframe: true, duration, data: Bytes::copy_from_slice(data) }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::ZlibEncoder;

    fn track(codec: &str) -> Track {
        Track {
            number: 4,
            uid: 0,
            kind: TrackKind::Text,
            codec_id: codec.into(),
            codec_private: Vec::new(),
            language: "eng".into(),
            name: String::new(),
            default: true,
            forced: false,
            default_duration_ns: None,
            video: None,
            audio: None,
            header_strip: None,
            zlib: false,
            unsupported: None,
        }
    }

    fn vtt(codec: &str, frames: &[Frame]) -> String {
        to_webvtt(frames, &track(codec), 1_000_000, 0).unwrap()
    }

    #[test]
    fn times_take_the_scale_and_the_offset() {
        let f = [frame(4, 500, Some(1500), b"x")];
        let out = to_webvtt(&f, &track("S_TEXT/UTF8"), 1_000_000, 83).unwrap();
        assert!(out.contains("00:00:00.583 --> 00:00:02.083"), "{out}");
    }

    #[test]
    fn compressed_blocks_inflate_within_the_limit() {
        let deflate = |data: &[u8]| {
            let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
            e.write_all(data).unwrap();
            Bytes::from(e.finish().unwrap())
        };
        let t = Track { zlib: true, ..track("S_TEXT/UTF8") };
        assert_eq!(block_text(&t, &deflate(b"hello")).unwrap(), "hello");
        assert_eq!(block_text(&t, &Bytes::from_static(b"not zlib")), None);
        assert_eq!(block_text(&t, &deflate(&vec![b'a'; (MAX_BLOCK + 1) as usize])), None);
        assert!(block_text(&t, &deflate(&vec![b'a'; MAX_BLOCK as usize])).is_some());
        // Plain blocks come back as they are, in bytes of their own.
        assert_eq!(block_text(&track("S_TEXT/UTF8"), &Bytes::from_static(b"\x78 raw")).unwrap(), "\x78 raw");
    }

    #[test]
    fn plain_text_keeps_whitelisted_tags_and_escapes_the_rest() {
        let f = [frame(4, 1000, Some(500), b"<i>Hi</i> & <script>x</script> <B>b</B>\r\nline2 -->")];
        let out = vtt("S_TEXT/UTF8", &f);
        assert_eq!(
            out,
            "WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n\n00:00:01.000 --> 00:00:01.500\n<i>Hi</i> &amp; &lt;script&gt;x&lt;/script&gt; <b>b</b>\nline2 --&gt;\n\n"
        );
        assert!(!out.contains("-->\n") || out.matches("-->").count() == 1, "only the timing line has an arrow");
    }

    #[test]
    fn ass_lines_lose_override_blocks_and_break_on_n() {
        let f = [frame(4, 0, Some(2000), b"5,0,Default,,0,0,0,,{\\an8\\i1}Hello, there\\Nsecond{\\b0} line")];
        assert_eq!(
            vtt("S_TEXT/ASS", &f),
            "WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n\n00:00:00.000 --> 00:00:02.000\nHello, there\nsecond line\n\n"
        );
        // Too few fields: dropped, not a panic.
        assert_eq!(
            vtt("S_TEXT/SSA", &[frame(4, 0, Some(10), b"1,2,3")]),
            "WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n\n"
        );
    }

    #[test]
    fn ass_drawings_are_not_text() {
        let f = [frame(4, 0, Some(10), b"1,0,Sign,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100{\\p0}Sign {\\pos(1,2)}text")];
        assert_eq!(vtt("S_TEXT/ASS", &f), format!("{HEADER}00:00:00.000 --> 00:00:00.010\nSign text\n\n"));
        let only = [frame(4, 0, Some(10), b"1,0,Sign,,0,0,0,,{\\p2\\fs3}m 0 0 l 1 1")];
        assert_eq!(vtt("S_TEXT/ASS", &only), HEADER, "a drawing alone is no cue");
    }

    #[test]
    fn styling_of_subtitle_files_is_removed_not_shown() {
        let f = [frame(
            4,
            0,
            Some(10),
            b"{\\an8}<font color=\"#ffff00\">Top</font> <c.yellow>a</c> <v Bob>b</v> {plain} I <3 x <y> <Font>z</FONT>",
        )];
        assert_eq!(
            vtt("S_TEXT/UTF8", &f),
            format!("{HEADER}00:00:00.000 --> 00:00:00.010\nTop a b {{plain}} I &lt;3 x &lt;y&gt; z\n\n")
        );
        // Removing a tag cannot let another one through.
        let f = [frame(4, 0, Some(10), b"<<font>script>x<font")];
        assert_eq!(
            vtt("S_TEXT/UTF8", &f),
            format!("{HEADER}00:00:00.000 --> 00:00:00.010\n&lt;script&gt;x&lt;font\n\n")
        );
        let f = [frame(4, 0, Some(10), b"<scratch> {\\an8 open")];
        assert_eq!(
            vtt("S_TEXT/UTF8", &f),
            format!("{HEADER}00:00:00.000 --> 00:00:00.010\n&lt;scratch&gt; {{\\an8 open\n\n")
        );
    }

    #[test]
    fn webvtt_entities_are_kept_and_blank_lines_cannot_split_a_cue() {
        let f = [frame(4, 61_000, Some(1000), b"a &amp; b &lt;\n\n\nc")];
        assert_eq!(
            vtt("D_WEBVTT/SUBTITLES", &f),
            "WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n\n00:01:01.000 --> 00:01:02.000\na &amp; b &lt;\nc\n\n"
        );
    }

    #[test]
    fn cues_without_duration_or_text_are_dropped_and_output_is_sorted() {
        let f = [
            frame(4, 5000, Some(100), b"later"),
            frame(4, 1000, None, b"no duration"),
            frame(4, 2000, Some(0), b"zero"),
            frame(4, 3000, Some(100), b"  \x01 "),
            frame(4, 1000, Some(100), b"first"),
            frame(4, -5, Some(100), b"negative time"),
        ];
        let out = vtt("S_TEXT/UTF8", &f);
        assert_eq!(
            out,
            "WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:0\n\n00:00:01.000 --> 00:00:01.100\nfirst\n\n00:00:05.000 --> 00:00:05.100\nlater\n\n"
        );
    }

    #[test]
    fn long_times_and_the_timecode_scale() {
        assert_eq!(timestamp(3_723_004), "01:02:03.004");
        assert_eq!(timestamp(100 * 3_600_000), "100:00:00.000");
        // A scale of 1 ms per unit vs. 10 ms per unit.
        let f = [frame(4, 150, Some(50), b"x")];
        assert!(to_webvtt(&f, &track("S_TEXT/UTF8"), 10_000_000, 0).unwrap().contains("00:00:01.500 --> 00:00:02.000"));
    }

    #[test]
    fn limits_and_wrong_codecs() {
        assert!(matches!(to_webvtt(&[], &track("S_HDMV/PGS"), 1_000_000, 0), Err(VttError::NotText(_))));
        let many: Vec<Frame> = (0..=MAX_CUES as i64).map(|i| frame(4, i * 10, Some(5), b"x")).collect();
        assert_eq!(to_webvtt(&many, &track("S_TEXT/UTF8"), 1_000_000, 0), Err(VttError::TooLarge));
        let big = vec![b'a'; 1 << 20];
        let f: Vec<Frame> = (0..6).map(|i| frame(4, i * 10_000, Some(5000), &big)).collect();
        assert_eq!(to_webvtt(&f, &track("S_TEXT/UTF8"), 1_000_000, 0), Err(VttError::TooLarge));
        assert!(!is_supported(&Track { kind: TrackKind::Video, ..track("S_TEXT/UTF8") }));
    }

    /// A megabyte of tags that never end (a kilobyte in a compressed block) is read once, not once per
    /// tag: that took minutes. The limit is far above what one pass needs on a busy machine.
    #[test]
    fn tags_that_never_end_cost_one_pass() {
        let began = std::time::Instant::now();
        let block = "<c ".repeat(1 << 18);
        let frames = [frame(4, 0, Some(5), block.as_bytes()), frame(4, 10, Some(5), block.as_bytes())];
        let out = to_webvtt(&frames, &track("S_TEXT/UTF8"), 1_000_000, 0).unwrap();
        assert!(out.contains("&lt;c &lt;c"));
        assert!(began.elapsed() < std::time::Duration::from_secs(10), "{:?}", began.elapsed());
        assert_eq!(finish("<font color=red>a</font>").as_deref(), Some("a"));
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        let mut s = 7u64;
        for n in 0..300usize {
            let data: Vec<u8> = (0..n % 90)
                .map(|_| {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    (s >> 9) as u8
                })
                .collect();
            for codec in ["S_TEXT/UTF8", "S_TEXT/ASS", "D_WEBVTT/SUBTITLES"] {
                let out = to_webvtt(&[frame(4, 0, Some(5), &data)], &track(codec), 1_000_000, 0).unwrap();
                assert!(!out.contains("-->\n-->"));
            }
        }
    }
}
