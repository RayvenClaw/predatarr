//! What a file's format is, as the format counts group it (docs/specs/library-browser.md §7).
//! `library_file` keeps the raw values the *arr's media info gave in columns; the labels below are
//! made when the counts are read, so a new spelling needs no migration.

use super::FileDetail;

/// The columns `library_file` keeps for the counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileFormat {
    /// Lowercase, as the *arr wrote it (`x265`, `h264`, `av1`).
    pub video_codec: Option<String>,
    /// The *arr's own text (`HDR10`, `DV HDR10`, empty for SDR); `None`: no media info.
    pub dynamic_range: Option<String>,
    /// Vertical resolution of the quality; `None`: unknown.
    pub resolution: Option<i64>,
    pub audio_codec: Option<String>,
    /// File extension, lowercase, 1 to 5 letters or digits.
    pub container: Option<String>,
}

fn lower(v: &Option<String>) -> Option<String> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_ascii_lowercase)
}

/// The extension of the file name in `path` (either kind of slash), if it looks like one.
pub fn container_of(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next()?;
    let (_, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    (!ext.is_empty() && ext.len() <= 5 && ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
        .then_some(ext)
}

impl FileFormat {
    pub fn of(d: &FileDetail) -> Self {
        Self {
            video_codec: lower(&d.video_codec),
            dynamic_range: d.video_dynamic_range.as_deref().map(|s| s.trim().to_owned()),
            resolution: d.resolution.filter(|r| *r > 0),
            audio_codec: lower(&d.audio_codec),
            container: container_of(&d.relative_path),
        }
    }
}

pub const UNKNOWN: &str = "Unknown";

pub fn video_label(raw: Option<&str>) -> String {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else { return UNKNOWN.into() };
    let k: String = raw.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    match k.as_str() {
        "x265" | "h265" | "hevc" => "HEVC".into(),
        "x264" | "h264" | "avc" | "avc1" => "H.264".into(),
        "av1" => "AV1".into(),
        "vp9" => "VP9".into(),
        "vc1" => "VC-1".into(),
        "mpeg2" | "mpeg2video" => "MPEG-2".into(),
        "mpeg4" | "xvid" | "divx" => "MPEG-4".into(),
        _ => raw.chars().take(24).collect::<String>().to_ascii_uppercase(),
    }
}

/// SDR when the media info lists no dynamic range; `Unknown` when there is no media info.
pub fn hdr_label(raw: Option<&str>) -> String {
    let Some(raw) = raw else { return UNKNOWN.into() };
    let up = raw.trim().to_ascii_uppercase();
    if up.is_empty() {
        return "SDR".into();
    }
    if up.contains("DV") || up.contains("DOLBY") {
        return "Dolby Vision".into();
    }
    if up.contains("HDR10PLUS") || up.contains("HDR10+") {
        return "HDR10+".into();
    }
    if up.contains("HLG") {
        return "HLG".into();
    }
    if up.contains("HDR") || up.contains("PQ") {
        return "HDR10".into();
    }
    raw.chars().take(24).collect()
}

pub fn resolution_label(raw: Option<i64>) -> String {
    match raw {
        None => UNKNOWN.into(),
        Some(r) if r >= 2160 => "2160p".into(),
        Some(r) if r >= 1080 => "1080p".into(),
        Some(r) if r >= 720 => "720p".into(),
        Some(r) if r >= 576 => "576p".into(),
        Some(r) if r >= 480 => "480p".into(),
        Some(_) => "Below 480p".into(),
    }
}

pub fn audio_label(raw: Option<&str>) -> String {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else { return UNKNOWN.into() };
    let k: String = raw.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    let has = |s: &str| k.contains(s);
    let label = if has("truehd") {
        "TrueHD"
    } else if has("eac3") || has("ddplus") {
        "E-AC-3"
    } else if has("ac3") {
        "AC-3"
    } else if has("dtshd") || has("dtsma") {
        "DTS-HD"
    } else if has("dtsx") {
        "DTS:X"
    } else if has("dts") {
        "DTS"
    } else if has("aac") {
        "AAC"
    } else if has("flac") {
        "FLAC"
    } else if has("mp3") || has("mpeglayer3") {
        "MP3"
    } else if has("opus") {
        "Opus"
    } else if has("vorbis") {
        "Vorbis"
    } else if has("pcm") {
        "PCM"
    } else {
        return raw.chars().take(24).collect::<String>().to_ascii_uppercase();
    };
    label.into()
}

pub fn container_label(raw: Option<&str>) -> String {
    raw.filter(|s| !s.is_empty()).map_or_else(|| UNKNOWN.into(), str::to_ascii_uppercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_group_the_spellings_of_one_format() {
        for raw in ["x265", "H265", "HEVC", " hevc "] {
            assert_eq!(video_label(Some(raw)), "HEVC");
        }
        assert_eq!(video_label(Some("h264")), "H.264");
        assert_eq!(video_label(Some("AV1")), "AV1");
        assert_eq!(video_label(Some("vc-1")), "VC-1");
        assert_eq!((video_label(None), video_label(Some(""))), (UNKNOWN.into(), UNKNOWN.into()));
        assert_eq!(video_label(Some("Weird")), "WEIRD");
        assert_eq!(hdr_label(Some("")), "SDR");
        assert_eq!(hdr_label(None), UNKNOWN);
        for raw in ["DV", "DV HDR10", "DolbyVision"] {
            assert_eq!(hdr_label(Some(raw)), "Dolby Vision", "{raw}");
        }
        assert_eq!(hdr_label(Some("HDR10Plus")), "HDR10+");
        assert_eq!(hdr_label(Some("HDR10")), "HDR10");
        assert_eq!(hdr_label(Some("PQ")), "HDR10");
        assert_eq!(hdr_label(Some("HLG")), "HLG");
        assert_eq!(resolution_label(Some(1080)), "1080p");
        assert_eq!(resolution_label(Some(2160)), "2160p");
        assert_eq!(resolution_label(Some(360)), "Below 480p");
        assert_eq!(resolution_label(None), UNKNOWN);
        for (raw, label) in [
            ("TrueHD Atmos", "TrueHD"),
            ("EAC3", "E-AC-3"),
            ("E-AC-3", "E-AC-3"),
            ("AC3", "AC-3"),
            ("DTS-HD MA", "DTS-HD"),
            ("DTS", "DTS"),
            ("AAC", "AAC"),
            ("FLAC", "FLAC"),
            ("MPEG Audio", "MPEG AUDIO"),
        ] {
            assert_eq!(audio_label(Some(raw)), label, "{raw}");
        }
        assert_eq!(container_label(Some("mkv")), "MKV");
    }

    #[test]
    fn the_container_is_the_extension_of_the_file_name() {
        assert_eq!(container_of("Movie (2020)/Movie.2020.MKV").as_deref(), Some("mkv"));
        assert_eq!(container_of("Show\\S01\\Ep.1.mp4").as_deref(), Some("mp4"));
        assert_eq!(container_of("dir.with.dots/Movie"), None, "a dot in a folder is not an extension");
        assert_eq!(container_of("Movie."), None);
        assert_eq!(container_of("Movie.longext"), None);
        assert_eq!(container_of("Movie.m 2"), None);
    }

    #[test]
    fn a_file_detail_keeps_its_raw_values() {
        let d = FileDetail {
            relative_path: "A/B.mkv".into(),
            resolution: Some(0),
            video_codec: Some("x265".into()),
            video_dynamic_range: Some("".into()),
            audio_codec: Some(" EAC3 ".into()),
            ..FileDetail::default()
        };
        let f = FileFormat::of(&d);
        assert_eq!(
            (
                f.video_codec.as_deref(),
                f.dynamic_range.as_deref(),
                f.resolution,
                f.audio_codec.as_deref(),
                f.container.as_deref()
            ),
            (Some("x265"), Some(""), None, Some("eac3"), Some("mkv"))
        );
    }
}
