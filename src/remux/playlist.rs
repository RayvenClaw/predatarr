//! HLS playlists (docs/specs/streaming.md §9.1): a VOD media playlist with exact segment durations,
//! a master playlist, and subtitle renditions. Pure text building; every value that comes from the
//! file is escaped before it goes into a quoted attribute.

use super::segmenter::Stream;

/// What the master playlist says about the one variant.
#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub bandwidth: u64,
    pub codecs: String,
    pub width: u32,
    pub height: u32,
    pub video_range: &'static str,
    pub frame_rate: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubRendition {
    pub name: String,
    pub language: String,
    pub default: bool,
    pub forced: bool,
    pub uri: String,
}

/// A value for a quoted attribute: control characters dropped, quotes and backslashes replaced, so
/// nothing a file says can end the attribute or the line.
pub fn quote(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).map(|c| if c == '"' || c == '\\' { '\'' } else { c }).take(128).collect()
}

/// `SDR`, `PQ` or `HLG` from the transfer characteristics code (16 = PQ, 18 = HLG).
pub fn video_range(transfer: Option<u8>) -> &'static str {
    match transfer {
        Some(16) => "PQ",
        Some(18) => "HLG",
        _ => "SDR",
    }
}

/// `12.345` for 12345 ms.
fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms.checked_div(1000).unwrap_or(0), ms.checked_rem(1000).unwrap_or(0))
}

/// No name twice in the group and at most one default, as HLS demands: Matroska's default flag is on
/// unless a file turns it off, so several tracks often carry it.
pub fn distinct_renditions(subs: Vec<SubRendition>) -> Vec<SubRendition> {
    let mut seen: Vec<String> = Vec::with_capacity(subs.len());
    let mut has_default = false;
    subs.into_iter()
        .map(|mut s| {
            let name = quote(&s.name);
            let mut unique = name.clone();
            let mut count = 1usize;
            while seen.contains(&unique) {
                count = count.saturating_add(1);
                unique = format!("{name} {count}");
            }
            seen.push(unique.clone());
            s.name = unique;
            s.default = s.default && !has_default;
            has_default = has_default || s.default;
            s
        })
        .collect()
}

/// The media playlist for audio choice `audio` (`None` = video only).
pub fn media_playlist(durations_ms: &[u64], audio: Option<usize>) -> String {
    let query = audio.map_or(String::new(), |a| format!("?audio={a}"));
    let target = durations_ms.iter().copied().max().unwrap_or(0).div_ceil(1000).max(1);
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:7\n");
    out.push_str(&format!("#EXT-X-TARGETDURATION:{target}\n"));
    out.push_str("#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    out.push_str(&format!("#EXT-X-MAP:URI=\"init.mp4{query}\"\n"));
    for (n, ms) in durations_ms.iter().enumerate() {
        out.push_str(&format!("#EXTINF:{},\nseg/{n}.m4s{query}\n", seconds(*ms)));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

/// The master playlist; it points at `index.m3u8` for audio choice `audio`.
pub fn master_playlist(v: &Variant, audio: Option<usize>, subs: &[SubRendition]) -> String {
    let query = audio.map_or(String::new(), |a| format!("?audio={a}"));
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for s in subs {
        out.push_str(&format!(
            "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"{}\",LANGUAGE=\"{}\",DEFAULT={},AUTOSELECT=YES,FORCED={},URI=\"{}\"\n",
            quote(&s.name),
            quote(&s.language),
            if s.default { "YES" } else { "NO" },
            if s.forced { "YES" } else { "NO" },
            quote(&s.uri),
        ));
    }
    out.push_str(&format!(
        "#EXT-X-STREAM-INF:BANDWIDTH={},CODECS=\"{}\",RESOLUTION={}x{},VIDEO-RANGE={}",
        v.bandwidth.max(1),
        quote(&v.codecs),
        v.width,
        v.height,
        v.video_range
    ));
    if let Some(fr) = v.frame_rate.filter(|f| f.is_finite() && *f > 0.0 && *f < 1000.0) {
        out.push_str(&format!(",FRAME-RATE={fr:.3}"));
    }
    if !subs.is_empty() {
        out.push_str(",SUBTITLES=\"subs\"");
    }
    out.push_str(&format!("\nindex.m3u8{query}\n"));
    out
}

/// The playlist of subtitle track `k`: one WebVTT document per video segment.
pub fn subtitle_playlist(durations_ms: &[u64], k: usize) -> String {
    let target = durations_ms.iter().copied().max().unwrap_or(0).div_ceil(1000).max(1);
    let mut out = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{target}\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n"
    );
    for (n, ms) in durations_ms.iter().enumerate() {
        out.push_str(&format!("#EXTINF:{},\n{k}-{n}.vtt\n", seconds(*ms)));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

/// The variant of `stream`, for a file of `file_bytes`, with audio choice `audio`.
pub fn variant_for(stream: &Stream, file_bytes: u64, audio: Option<usize>) -> Variant {
    let mut codecs = stream.video_entry().codec_string.clone();
    if let Some(a) = audio.and_then(|i| stream.audio().get(i)) {
        codecs.push(',');
        codecs.push_str(&a.entry.codec_string);
    }
    let video = stream.video().video.as_ref();
    let secs = stream.duration_ms().div_ceil(1000).max(1);
    let frame_rate = stream.video().default_duration_ns.filter(|ns| *ns > 0).map(|ns| 1e9 / ns as f64);
    Variant {
        bandwidth: file_bytes.saturating_mul(8).checked_div(secs).unwrap_or(0),
        codecs,
        width: video.map_or(0, |v| v.width),
        height: video.map_or(0, |v| v.height),
        video_range: video_range(video.and_then(|v| v.colour.transfer)),
        frame_rate,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::remux::fixtures::H264;
    use crate::vfs::read::MemFile;

    #[test]
    fn the_media_playlist_lists_every_segment_with_exact_durations() {
        let p = media_playlist(&[4_000, 4_041, 1_500], Some(1));
        let lines: Vec<&str> = p.lines().collect();
        assert_eq!(&lines[..3], &["#EXTM3U", "#EXT-X-VERSION:7", "#EXT-X-TARGETDURATION:5"]);
        assert!(p.contains("#EXT-X-MAP:URI=\"init.mp4?audio=1\"\n"));
        assert!(p.contains("#EXTINF:4.041,\nseg/1.m4s?audio=1\n"));
        assert!(p.contains("#EXTINF:1.500,\nseg/2.m4s?audio=1\n"));
        assert!(p.ends_with("#EXT-X-ENDLIST\n"));
        assert_eq!(p.matches("#EXTINF").count(), 3);
        let video_only = media_playlist(&[2_000], None);
        assert!(video_only.contains("URI=\"init.mp4\"") && video_only.contains("seg/0.m4s\n"));
        assert!(media_playlist(&[], None).contains("TARGETDURATION:1"));
    }

    #[test]
    fn the_master_playlist_describes_the_variant_and_the_subtitles() {
        let v = Variant {
            bandwidth: 8_000_000,
            codecs: "hvc1.2.4.L153.B0,mp4a.40.2".into(),
            width: 3840,
            height: 2160,
            video_range: "PQ",
            frame_rate: Some(23.976_023),
        };
        let subs = [SubRendition {
            name: "English \"SDH\"\nline".into(),
            language: "eng".into(),
            default: true,
            forced: false,
            uri: "subs/0.m3u8".into(),
        }];
        let m = master_playlist(&v, Some(0), &subs);
        assert!(m.contains("NAME=\"English 'SDH'line\""), "{m}");
        assert!(m.contains("BANDWIDTH=8000000,CODECS=\"hvc1.2.4.L153.B0,mp4a.40.2\",RESOLUTION=3840x2160,VIDEO-RANGE=PQ,FRAME-RATE=23.976,SUBTITLES=\"subs\"\nindex.m3u8?audio=0\n"));
        assert!(m.contains("DEFAULT=YES") && m.contains("FORCED=NO"));
        let plain = master_playlist(&v, None, &[]);
        assert!(!plain.contains("SUBTITLES") && plain.ends_with("index.m3u8\n"));
    }

    #[test]
    fn file_derived_text_cannot_break_out_of_a_quoted_attribute() {
        assert_eq!(quote("a\"b\\c\r\nd\u{7}e"), "a'b'cde");
        assert_eq!(quote(&"x".repeat(500)).len(), 128);
        for hostile in ["\",BANDWIDTH=1\n#EXT-X-ENDLIST", "x\"\r\n#EXTINF:1,"] {
            let q = quote(hostile);
            assert!(!q.contains('"') && !q.contains('\n') && !q.contains('\r'));
        }
    }

    #[test]
    fn a_group_has_one_default_and_no_name_twice() {
        let sub = |name: &str, default| SubRendition {
            name: name.into(),
            language: "en".into(),
            default,
            forced: false,
            uri: String::new(),
        };
        let out = distinct_renditions(vec![
            sub("English", false),
            sub("English", true),
            sub("English", true),
            sub("German", true),
            sub("A\"B", false),
            sub("A'B", false),
        ]);
        let names: Vec<&str> = out.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["English", "English 2", "English 3", "German", "A'B", "A'B 2"]);
        let defaults: Vec<bool> = out.iter().map(|s| s.default).collect();
        assert_eq!(defaults, [false, true, false, false, false, false]);
    }

    #[test]
    fn ranges_and_the_subtitle_playlist() {
        assert_eq!(
            (video_range(Some(16)), video_range(Some(18)), video_range(Some(1)), video_range(None)),
            ("PQ", "HLG", "SDR", "SDR")
        );
        let s = subtitle_playlist(&[4_000, 5_500], 2);
        assert!(s.contains("TARGETDURATION:6") && s.contains("#EXTINF:4.000,\n2-0.vtt\n#EXTINF:5.500,\n2-1.vtt\n"));
        assert!(s.ends_with("#EXT-X-ENDLIST\n"));
    }

    #[tokio::test]
    async fn the_variant_of_a_real_file() {
        let s = Stream::open(Arc::new(MemFile(H264.to_vec()))).await.unwrap();
        let v = variant_for(&s, H264.len() as u64, Some(1));
        assert_eq!(v.codecs, "avc1.64000c,ac-3");
        assert_eq!((v.width, v.height, v.video_range), (320, 180, "SDR"));
        assert!(v.bandwidth > 100_000, "{}", v.bandwidth);
        let durations: Vec<u64> = (0..s.segment_count()).map(|n| s.segment_ms(n).unwrap()).collect();
        let p = media_playlist(&durations, Some(1));
        assert_eq!(p.matches("seg/").count(), s.segment_count());
    }
}
