//! Matroska text tracks to one WebVTT document for the whole film (docs/specs/streaming.md §10).
//! Subtitle text comes from the uploader, so only a few formatting tags survive and everything else
//! is escaped.

use bytes::Bytes;

use super::blocks::{Frame, TrackRule, parse_cluster};
use super::mkv::{self, MkvError, MkvIndex, Track, TrackKind};
use crate::vfs::read::ReadAt;

pub const MAX_CUES: usize = 100_000;
pub const MAX_OUTPUT: usize = 4 << 20;
/// Text bytes kept while collecting a track's blocks. The clusters themselves are not counted: a
/// subtitle track is spread over the whole film, so reading it passes every video byte.
pub const MAX_TEXT: usize = 16 << 20;
const MAX_CLUSTERS: usize = 200_000;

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

/// The text blocks of `track`, in file order. Reading fails once the text kept passes [`MAX_TEXT`].
pub async fn read_frames(src: &dyn ReadAt, index: &MkvIndex, track: &Track) -> Result<Vec<Frame>, MkvError> {
    read_frames_within(src, index, track, MAX_TEXT).await
}

async fn read_frames_within(
    src: &dyn ReadAt,
    index: &MkvIndex,
    track: &Track,
    max_text: usize,
) -> Result<Vec<Frame>, MkvError> {
    let rule = TrackRule { number: track.number, strip: track.header_strip.clone(), frame_units: None };
    let mut frames = Vec::new();
    let mut kept = 0usize;
    let mut pos = mkv::next_cluster_pos(src, index, index.segment_start).await?;
    for _ in 0..MAX_CLUSTERS {
        let Some(at) = pos else { break };
        let (cluster, next) = mkv::read_cluster(src, at).await?;
        for mut f in parse_cluster(&cluster, std::slice::from_ref(&rule))? {
            // A copy, so the frame does not keep its whole cluster (video included) alive.
            f.data = Bytes::copy_from_slice(&f.data);
            kept = kept.saturating_add(f.data.len());
            frames.push(f);
        }
        if kept > max_text {
            return Err(MkvError::Corrupt("subtitle text exceeds the size limit"));
        }
        pos = mkv::next_cluster_pos(src, index, next).await?;
    }
    Ok(frames)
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
            let mut out = String::with_capacity(body.len());
            let mut in_override = false;
            for c in body.chars() {
                match c {
                    '{' => in_override = true,
                    '}' if in_override => in_override = false,
                    _ if in_override => {}
                    _ => out.push(c),
                }
            }
            out.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ")
        }
        Format::Plain | Format::WebVtt => raw.into_owned(),
    };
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

/// The whole track as WebVTT. `offset_ms` is added to every time (the video timeline's shift).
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
    let mut out = String::from("WEBVTT\n\n");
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
    use crate::remux::fixtures::H264;
    use crate::vfs::read::MemFile;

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
            unsupported: None,
        }
    }

    fn vtt(codec: &str, frames: &[Frame]) -> String {
        to_webvtt(frames, &track(codec), 1_000_000, 0).unwrap()
    }

    #[tokio::test]
    async fn the_real_track_gives_the_two_cues_of_the_source_srt() {
        let src = MemFile(H264.to_vec());
        let index = mkv::open(&src).await.unwrap();
        let t = index.tracks.iter().find(|t| t.kind == TrackKind::Text).unwrap().clone();
        assert!(is_supported(&t));
        let frames = read_frames(&src, &index, &t).await.unwrap();
        let out = to_webvtt(&frames, &t, index.timecode_scale, 0).unwrap();
        let srt = include_str!("../../tests/fixtures/mkv/subs.srt");
        // Same cues as the source file: timing lines (comma -> dot) and text.
        let expected: String = "WEBVTT\n\n".to_owned()
            + &srt
                .split("\n\n")
                .filter(|b| !b.trim().is_empty())
                .map(|b| b.lines().skip(1).collect::<Vec<_>>().join("\n").replacen(',', ".", 1).replacen(',', ".", 1))
                .collect::<Vec<_>>()
                .join("\n\n")
            + "\n\n";
        assert_eq!(out, expected);
        // The offset shifts every time.
        let shifted = to_webvtt(&frames, &t, index.timecode_scale, 83).unwrap();
        assert!(shifted.contains("00:00:00.583 --> 00:00:02.083"));
    }

    #[tokio::test]
    async fn the_text_kept_is_bounded_but_the_video_read_is_not() {
        let src = MemFile(H264.to_vec());
        let index = mkv::open(&src).await.unwrap();
        let t = index.tracks.iter().find(|t| t.kind == TrackKind::Text).unwrap().clone();
        let all = read_frames(&src, &index, &t).await.unwrap();
        let size: usize = all.iter().map(|f| f.data.len()).sum();
        assert!(H264.len() > size, "the clusters hold more than the text");
        assert!(read_frames_within(&src, &index, &t, size).await.is_ok());
        assert!(read_frames_within(&src, &index, &t, size - 1).await.is_err());
    }

    #[test]
    fn plain_text_keeps_whitelisted_tags_and_escapes_the_rest() {
        let f = [frame(4, 1000, Some(500), b"<i>Hi</i> & <script>x</script> <B>b</B>\r\nline2 -->")];
        let out = vtt("S_TEXT/UTF8", &f);
        assert_eq!(
            out,
            "WEBVTT\n\n00:00:01.000 --> 00:00:01.500\n<i>Hi</i> &amp; &lt;script&gt;x&lt;/script&gt; <b>b</b>\nline2 --&gt;\n\n"
        );
        assert!(!out.contains("-->\n") || out.matches("-->").count() == 1, "only the timing line has an arrow");
    }

    #[test]
    fn ass_lines_lose_override_blocks_and_break_on_n() {
        let f = [frame(4, 0, Some(2000), b"5,0,Default,,0,0,0,,{\\an8\\i1}Hello, there\\Nsecond{\\b0} line")];
        assert_eq!(vtt("S_TEXT/ASS", &f), "WEBVTT\n\n00:00:00.000 --> 00:00:02.000\nHello, there\nsecond line\n\n");
        // Too few fields: dropped, not a panic.
        assert_eq!(vtt("S_TEXT/SSA", &[frame(4, 0, Some(10), b"1,2,3")]), "WEBVTT\n\n");
    }

    #[test]
    fn webvtt_entities_are_kept_and_blank_lines_cannot_split_a_cue() {
        let f = [frame(4, 61_000, Some(1000), b"a &amp; b &lt;\n\n\nc")];
        assert_eq!(vtt("D_WEBVTT/SUBTITLES", &f), "WEBVTT\n\n00:01:01.000 --> 00:01:02.000\na &amp; b &lt;\nc\n\n");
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
        assert_eq!(out, "WEBVTT\n\n00:00:01.000 --> 00:00:01.100\nfirst\n\n00:00:05.000 --> 00:00:05.100\nlater\n\n");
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
