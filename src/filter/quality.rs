//! What a release title says about its quality, read the way Radarr and Sonarr read it, but only
//! where predatarr is sure (docs/specs/release-filter.md §5). Every pattern recognised here is
//! checked against the real *arr's parser in `tests/filter_corpus.rs`; anything else is `None`.

use crate::arr::ArrKind;

/// Longest title judged; longer ones parse as unknown.
pub const MAX_TITLE: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Cam,
    Telesync,
    Hdtv,
    WebDl,
    WebRip,
    Bluray,
    Remux,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    pub source: Source,
    /// Vertical resolution; 0 for CAM and TELESYNC, as in the *arr.
    pub resolution: u32,
}

impl Quality {
    /// The *arr's name for this quality.
    pub fn name(self, kind: ArrKind) -> &'static str {
        use Source::*;
        match (self.source, self.resolution, kind) {
            (Cam, _, _) => "CAM",
            (Telesync, _, _) => "TELESYNC",
            (Remux, 1080, ArrKind::Radarr) => "Remux-1080p",
            (Remux, _, ArrKind::Radarr) => "Remux-2160p",
            (Remux, 1080, ArrKind::Sonarr) => "Bluray-1080p Remux",
            (Remux, _, ArrKind::Sonarr) => "Bluray-2160p Remux",
            (Bluray, 480, _) => "Bluray-480p",
            (Bluray, 576, _) => "Bluray-576p",
            (Bluray, 720, _) => "Bluray-720p",
            (Bluray, 1080, _) => "Bluray-1080p",
            (Bluray, _, _) => "Bluray-2160p",
            (WebDl, 480, _) => "WEBDL-480p",
            (WebDl, 720, _) => "WEBDL-720p",
            (WebDl, 1080, _) => "WEBDL-1080p",
            (WebDl, _, _) => "WEBDL-2160p",
            (WebRip, 480, _) => "WEBRip-480p",
            (WebRip, 720, _) => "WEBRip-720p",
            (WebRip, 1080, _) => "WEBRip-1080p",
            (WebRip, _, _) => "WEBRip-2160p",
            // Only a title without any source falls back to it (`480p.x264`).
            (Hdtv, 480, _) => "SDTV",
            (Hdtv, 720, _) => "HDTV-720p",
            (Hdtv, 1080, _) => "HDTV-1080p",
            (Hdtv, _, _) => "HDTV-2160p",
        }
    }

    /// The value of the *arr's `SourceSpecification` enum for this quality (spec §13 P4).
    pub fn source_value(self, kind: ArrKind) -> i64 {
        use Source::*;
        match (self.source, kind) {
            (Cam, _) => 1,
            (Telesync, _) => 2,
            (Hdtv, ArrKind::Radarr) => 6,
            (WebDl, ArrKind::Radarr) => 7,
            (WebRip, ArrKind::Radarr) => 8,
            (Bluray | Remux, ArrKind::Radarr) => 9,
            (Hdtv, ArrKind::Sonarr) => 1,
            (WebDl, ArrKind::Sonarr) => 3,
            (WebRip, ArrKind::Sonarr) => 4,
            (Bluray, ArrKind::Sonarr) => 6,
            (Remux, ArrKind::Sonarr) => 7,
        }
    }

    /// Radarr's `QualityModifierSpecification` value: remux 5, none 0.
    pub fn modifier_value(self) -> i64 {
        if self.source == Source::Remux { 5 } else { 0 }
    }
}

/// What predatarr could read from a title. `None` means unknown, never "absent".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    pub quality: Option<Quality>,
    /// A `PROPER`, `REPACK` or `v2`+ marker: possibly the *arr's revision upgrade.
    pub revised: bool,
    pub group: Option<String>,
}

const RESOLUTIONS: [(&str, u32); 5] = [("480p", 480), ("576p", 576), ("720p", 720), ("1080p", 1080), ("2160p", 2160)];

/// Tokens that change how the *arr reads a title in ways this parser does not follow (other
/// sources, disk images, other resolution spellings): any of them makes the quality unknown.
const UNSURE: &[&str] = &[
    "dlrip",
    "webmux",
    "webdlmux",
    "bdremux",
    "brremux",
    "bdmux",
    "uhd2bd",
    "uhdbd",
    "bdiso",
    "bdmv",
    "iso",
    "complete",
    "bd25",
    "bd50",
    "brdisk",
    "rawhd",
    "1080i",
    "mpeg2",
    "3d",
    "sbs",
    "hsbs",
    "dvd",
    "dvdrip",
    "dvdr",
    "dvd9",
    "dvd5",
    "ntsc",
    "pal",
    "scr",
    "screener",
    "dvdscr",
    "regional",
    "workprint",
    "wp",
    "telecine",
    "tc",
    "hdtc",
    "hdrip",
    "hc",
    "pdtv",
    "sdtv",
    "dsr",
    "tvrip",
    "hddvd",
    "hdtvrip",
    "tsrip",
    "hdtsrip",
    "pdvd",
    "amazonhd",
    "amazonsd",
    "ituneshd",
    "netflixhd",
    "netflixuhd",
    "webhd",
    "hbomaxhd",
    "disneyhd",
    "maxdomehd",
    "xvidvd",
    "1440p",
    "fhd",
    "960p",
    "360p",
    "540p",
    "1920x1080",
    "3840x2160",
    "640x480",
    "848x480",
    "4kto1080p",
];
const UNSURE_PAIRS: &[(&str, &str)] =
    &[("web", "rip"), ("br", "disk"), ("raw", "hd"), ("mpeg", "2"), ("hd", "dvd"), ("hd", "ts"), ("hd", "cam")];

/// Video codecs a Blu-ray encode names; a Blu-ray title without one may be a disk image.
const ENCODES: &[&str] = &["x264", "x265", "h264", "h265", "hevc", "xvid"];
/// Codec names after which a bare `WEB` is the *arr's WEB-DL.
const WEB_CODECS: &[&str] = &["x264", "x265", "h264", "h265", "avc", "hevc"];

/// Tokens that may stand in front of `-GROUP` (spec §5.4).
const BEFORE_GROUP: &[&str] = &[
    "x264", "x265", "h264", "h265", "264", "265", "hevc", "avc", "xvid", "10bit", "8bit", "hdr", "hdr10", "dv",
    "atmos", "truehd", "dts", "ma", "aac", "ac3", "eac3", "flac", "ddp", "dd", "bluray", "web", "webrip", "webdl",
    "remux", "hdtv",
];
const SUFFIXES: &[&str] = &["[rartv]", "[rarbg]", "[eztv]", "[ettv]"];

struct Token {
    text: String,
    /// The separator right before this token (`'\0'` for the first one).
    before: char,
}

fn is_sep(c: char) -> bool {
    matches!(c, '.' | ' ' | '-' | '[' | ']' | '(' | ')')
}

/// Split on the separators the *arr's word boundaries see. `_` is a word character in its regexes,
/// so `_HDTV_` is not a marker to it, and not split here.
fn tokens(title: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut before = '\0';
    let mut cur = String::new();
    for c in title.chars() {
        if is_sep(c) {
            if !cur.is_empty() {
                out.push(Token { text: std::mem::take(&mut cur), before });
            }
            before = c;
        } else {
            cur.extend(c.to_lowercase());
        }
    }
    if !cur.is_empty() {
        out.push(Token { text: cur, before });
    }
    out
}

fn resolution_of(token: &str) -> Option<u32> {
    RESOLUTIONS.iter().find(|(t, _)| *t == token).map(|(_, r)| *r)
}

pub fn parse(title: &str, kind: ArrKind) -> Parsed {
    if title.len() > MAX_TITLE || title.chars().any(char::is_control) {
        return Parsed::default();
    }
    let t = tokens(title);
    Parsed { quality: quality(&t, kind), revised: revised(&t), group: group(title, kind) }
}

fn quality(t: &[Token], kind: ArrKind) -> Option<Quality> {
    let at = |i: usize| t.get(i).map(|x| x.text.as_str());
    let pair = |a: &str, b: &str| t.windows(2).any(|w| w[0].text == a && w[1].text == b);
    if t.iter().any(|x| UNSURE.contains(&x.text.as_str()) || is_regional(&x.text))
        || UNSURE_PAIRS.iter().any(|(a, b)| pair(a, b))
    {
        return None;
    }
    let mut sources: Vec<Source> = Vec::new();
    let mut add = |s: Source| {
        if !sources.contains(&s) {
            sources.push(s);
        }
    };
    let mut resolutions: Vec<u32> = Vec::new();
    let mut bare_web = false;
    for (i, x) in t.iter().enumerate() {
        match x.text.as_str() {
            "remux" => add(Source::Remux),
            "bluray" | "bdrip" | "brrip" => add(Source::Bluray),
            "blu" if at(i + 1) == Some("ray") => add(Source::Bluray),
            "webdl" => add(Source::WebDl),
            "web" if at(i + 1) == Some("dl") => add(Source::WebDl),
            "web" => {
                // A bare WEB is WEB-DL only where the *arr's patterns say so.
                let prev_res = i > 0 && matches!(at(i - 1), Some("720p" | "1080p" | "2160p"));
                let next = t.get(i + 1);
                let next_res = matches!(at(i + 1), Some("720p" | "1080p" | "2160p"));
                let dotted = matches!(x.before, '.' | ' ') && next.is_some_and(|n| matches!(n.before, '.' | ' '));
                let codec = at(i + 1).is_some_and(|n| WEB_CODECS.contains(&n))
                    || (at(i + 1) == Some("h") && matches!(at(i + 2), Some("264" | "265")));
                if prev_res || next_res || (dotted && codec) {
                    bare_web = true;
                    add(Source::WebDl);
                } else {
                    return None;
                }
            }
            "webrip" => add(Source::WebRip),
            "hdtv" => add(Source::Hdtv),
            "cam" | "hdcam" | "camrip" => add(Source::Cam),
            "ts" | "telesync" | "hdts" => add(Source::Telesync),
            // Sonarr reads it as 720p (`AsukaRaws … WEB-DL 1280x720`); Radarr was not probed.
            "1280x720" if kind == ArrKind::Sonarr => {
                if !resolutions.contains(&720) {
                    resolutions.push(720);
                }
            }
            "1280x720" => return None,
            "4k" => {
                if at(i + 1) != Some("uhd") {
                    return None;
                }
            }
            other => {
                if let Some(r) = resolution_of(other)
                    && !resolutions.contains(&r)
                {
                    resolutions.push(r);
                }
            }
        }
    }
    // Remux implies Blu-ray.
    if sources.contains(&Source::Remux) {
        sources.retain(|s| *s != Source::Bluray);
    }
    let has_4k = t.iter().any(|x| x.text == "4k");
    // Sonarr's anime rule reads a lone `BD` as Blu-ray, whatever the codec.
    let bd = t.iter().any(|x| x.text == "bd");
    if sources.is_empty() {
        // No source marker: the *arr falls back to the resolution alone (`1080p.x264` and
        // `[Group] Show - 12 (1080p)` are HDTV-1080p, `480p` SDTV), in Radarr and Sonarr alike.
        let ([r], false) = (&resolutions[..], has_4k) else { return None };
        return match (*r, bd, kind) {
            (1080, true, ArrKind::Sonarr) => Some(Quality { source: Source::Bluray, resolution: 1080 }),
            (_, true, _) => None,
            (480 | 720 | 1080 | 2160, false, _) => Some(Quality { source: Source::Hdtv, resolution: *r }),
            _ => None,
        };
    }
    let [source] = sources[..] else { return None };
    if bd && source != Source::Bluray {
        return None;
    }
    let resolution = match (&resolutions[..], has_4k) {
        ([], true) => Some(2160),
        ([r], false) => Some(*r),
        ([2160], true) => Some(2160),
        ([], false) => None,
        _ => return None,
    };
    // `WEB-DL.x264` names no resolution: WEBDL-480p in both *arrs, a bare `WEB.x264` in Sonarr.
    let resolution = match resolution {
        None if source == Source::WebDl && (!bare_web || kind == ArrKind::Sonarr) => Some(480),
        r => r,
    };
    let encoded = t.iter().any(|x| ENCODES.contains(&x.text.as_str()))
        || t.windows(2).any(|w| w[0].text == "h" && matches!(w[1].text.as_str(), "264" | "265"));
    let disk_codec = t.iter().any(|x| matches!(x.text.as_str(), "avc" | "vc1")) || pair("vc", "1");
    let ok = match source {
        Source::Cam | Source::Telesync => kind == ArrKind::Radarr && resolution.is_none(),
        Source::Remux => matches!(resolution, Some(1080 | 2160)),
        Source::Bluray => encoded && !disk_codec && matches!(resolution, Some(480 | 576 | 720 | 1080 | 2160)),
        Source::WebDl | Source::WebRip => matches!(resolution, Some(480 | 720 | 1080 | 2160)),
        Source::Hdtv => matches!(resolution, Some(720 | 1080 | 2160)),
    };
    ok.then(|| Quality { source, resolution: resolution.unwrap_or(0) })
}

/// Radarr's `R[0-9]` regional marker (R5 and the like).
fn is_regional(token: &str) -> bool {
    let b = token.as_bytes();
    b.len() == 2 && b[0] == b'r' && b[1].is_ascii_digit()
}

/// Generous on purpose: a revision makes the upgrade rule keep the release (spec §5.3).
fn revised(t: &[Token]) -> bool {
    t.iter().any(|x| {
        let s = x.text.as_str();
        let version = |v: &str| v.len() == 1 && v.as_bytes()[0].is_ascii_digit() && v != "0" && v != "1";
        s.starts_with("proper")
            || s.starts_with("repack")
            || s.starts_with("rerip")
            || s.strip_prefix('v').is_some_and(version)
            || s.char_indices()
                .any(|(i, c)| c == 'v' && i > 0 && s.as_bytes()[i - 1].is_ascii_digit() && version(&s[i + 1..]))
    })
}

/// Words the *arr's `ReleaseGroupRegex` refuses as a group after a dash (its negative lookbehind):
/// language tags and an `-ES` of `DTS-ES`.
const NOT_A_GROUP: &[&str] = &["es", "en", "cat"];
const NOT_A_GROUP_RADARR: &[&str] = &["eng", "jap", "ger", "fra", "fre", "ita", "hdrip"];

fn group(title: &str, kind: ArrKind) -> Option<String> {
    let mut rest = title.trim_end();
    for s in SUFFIXES {
        // `get`, not indexing: the cut may fall inside a multi-byte character (a Japanese title).
        let cut = rest.len().saturating_sub(s.len());
        if rest.get(cut..).is_some_and(|end| end.eq_ignore_ascii_case(s)) {
            rest = &rest[..cut];
        }
    }
    let (head, grp) = rest.rsplit_once('-')?;
    if !(2..=30).contains(&grp.len()) || !grp.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let lower = grp.to_ascii_lowercase();
    if NOT_A_GROUP.contains(&lower.as_str())
        || (kind == ArrKind::Radarr && NOT_A_GROUP_RADARR.contains(&lower.as_str()))
        || (grp.len() == 2 && grp.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let before = head.rsplit(is_sep).next()?.to_ascii_lowercase();
    let known =
        BEFORE_GROUP.contains(&before.as_str()) || (!before.is_empty() && before.bytes().all(|b| b.is_ascii_digit()));
    known.then(|| grp.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(title: &str, kind: ArrKind) -> Option<&'static str> {
        parse(title, kind).quality.map(|q| q.name(kind))
    }

    #[test]
    fn table_rows() {
        use ArrKind::{Radarr as R, Sonarr as S};
        for (title, radarr, sonarr) in [
            ("Movie.2020.1080p.BluRay.x264-GRP", Some("Bluray-1080p"), Some("Bluray-1080p")),
            ("Movie.2020.2160p.BluRay.REMUX.HEVC-GRP", Some("Remux-2160p"), Some("Bluray-2160p Remux")),
            ("Movie.2020.1080p.Remux.AVC-GRP", Some("Remux-1080p"), Some("Bluray-1080p Remux")),
            ("Movie.2020.720p.BRRip.x264-GRP", Some("Bluray-720p"), Some("Bluray-720p")),
            ("Movie.2020.1080p.Blu-Ray.x264-GRP", Some("Bluray-1080p"), Some("Bluray-1080p")),
            ("Movie.2020.4K.UHD.BluRay.x265-GRP", Some("Bluray-2160p"), Some("Bluray-2160p")),
            ("Movie.2020.1080p.UHD.BluRay.x265-GRP", Some("Bluray-1080p"), Some("Bluray-1080p")),
            ("Movie.2020.1080p.WEB-DL.DD5.1.H.264-GRP", Some("WEBDL-1080p"), Some("WEBDL-1080p")),
            ("Movie.2020.1080p.WEB.h264-GRP", Some("WEBDL-1080p"), Some("WEBDL-1080p")),
            ("Movie [1080p] [WEB-DL] [x264]", Some("WEBDL-1080p"), Some("WEBDL-1080p")),
            ("Movie.2020.1080p.WEBRip.x264-GRP", Some("WEBRip-1080p"), Some("WEBRip-1080p")),
            ("Movie.2020.720p.HDTV.x264-GRP", Some("HDTV-720p"), Some("HDTV-720p")),
            ("Movie.2020.HDCAM.x264-GRP", Some("CAM"), None),
            ("Movie.2020.TS.XViD-GRP", Some("TELESYNC"), None),
        ] {
            assert_eq!(q(title, R), radarr, "{title} (Radarr)");
            assert_eq!(q(title, S), sonarr, "{title} (Sonarr)");
        }
    }

    #[test]
    fn unsure_titles_are_unknown() {
        for title in [
            "Movie.2020.720p.WEB-Rip.x264-GRP",          // Radarr WEBRip, Sonarr WEBDL
            "Movie.2020.1080p.BluRay.AVC.DTS-HD.MA-GRP", // maybe a disk
            "Movie.2020.COMPLETE.UHD.BLURAY-GRP",
            "Movie.2020.1080i.HDTV.MPEG2-GRP",
            "Movie.2020.HDTV.x264-GRP",
            "Movie.2020.3D.1080p.BluRay.Half-SBS.x264-GRP",
            "Movie.2020.1080p.BluRay.WEB-DL.x264-GRP", // two sources
            "Movie.2020.720p.1080p.BluRay.x264-GRP",   // two resolutions
            "Movie.2020.R5.LiNE.XviD-GRP",
            "Movie.2020.DVDRip.XviD-GRP",
            "Movie.2020.1080p.HDCAM.x264-GRP",
            "Movie_2020_1080p_BluRay_x264-GRP",
            "Movie.2020.4K.x265-GRP", // no source, no plain resolution
            "Show.S01E01.576p.x264-GRP",
        ] {
            assert_eq!(parse(title, ArrKind::Radarr).quality, None, "{title}");
            assert_eq!(parse(title, ArrKind::Sonarr).quality, None, "{title}");
        }
        assert_eq!(parse(&"a".repeat(MAX_TITLE + 1), ArrKind::Radarr), Parsed::default());
        assert_eq!(parse("Movie.2020.1080p.BluRay.x264\n-GRP", ArrKind::Radarr), Parsed::default());
    }

    #[test]
    fn without_a_source_the_resolution_decides() {
        // Real Radarr 6.4 and Sonarr 4.0 (corpus): every such title falls back to the resolution.
        for kind in [ArrKind::Radarr, ArrKind::Sonarr] {
            let q = |t: &str| parse(t, kind).quality.map(|q| q.name(kind));
            assert_eq!(q("Movie.2020.1080p.x264-GRP"), Some("HDTV-1080p"));
            assert_eq!(q("Movie.2020.720p.HEVC.x265-MeGusta"), Some("HDTV-720p"));
            assert_eq!(q("Movie.2020.2160p.x265-GRP"), Some("HDTV-2160p"));
            assert_eq!(q("Movie.2020.480p.x264-mSD"), Some("SDTV"));
            assert_eq!(q("[SubsPlease] Show - 12 (1080p) [A1B2C3D4]"), Some("HDTV-1080p"));
        }
        // Radarr reads a bare WEB without a resolution differently (not probed).
        assert_eq!(parse("Movie.2020.WEB.x264-GRP", ArrKind::Radarr).quality, None);
        let web = |t: &str, k| parse(t, k).quality.map(|q| q.name(k));
        assert_eq!(web("Movie.2020.WEB-DL.x264-GRP", ArrKind::Radarr), Some("WEBDL-480p"));
        assert_eq!(web("Show.S01E12.WEB.x264-ANiURL", ArrKind::Sonarr), Some("WEBDL-480p"));
        assert_eq!(web("AsukaRaws-Show-04 Uncensored-WEB-DL 1280x720 x264 AAC", ArrKind::Sonarr), Some("WEBDL-720p"));
        assert_eq!(web("Movie.2020.WEB-DL.1280x720.x264-GRP", ArrKind::Radarr), None);
        // Sonarr's anime rule: a lone BD is Blu-ray, without the codec a Blu-ray encode needs.
        let bd = "[Retr0] Show - 03 - (1080p AV1 10bit BD Opus) [Tri Audio]";
        assert_eq!(parse(bd, ArrKind::Sonarr).quality.map(|q| q.name(ArrKind::Sonarr)), Some("Bluray-1080p"));
        assert_eq!(parse(bd, ArrKind::Radarr).quality, None, "not probed in Radarr");
        assert_eq!(parse("[Show] - 03 [BD 720p]", ArrKind::Sonarr).quality, None, "only 1080p was probed");
        assert_eq!(parse("Show.S01E01.BD.1080p.WEB-DL.x264-GRP", ArrKind::Sonarr).quality, None, "BD beside WEB-DL");
    }

    #[test]
    fn revisions() {
        for (title, revised) in [
            ("Movie.2020.PROPER.1080p.BluRay.x264-GRP", true),
            ("Movie.2020.REPACK2.720p.WEB-DL.x264-GRP", true),
            ("Show.S01E01.1080p.WEB-DL.x264.v2-GRP", true),
            ("Show.S01E01v3.1080p.WEB-DL.x264-GRP", true),
            ("Movie.2020.1080p.BluRay.x264-GRP", false),
            ("Movie.2020.1080p.WEB-DL.x264.v1-GRP", false),
        ] {
            assert_eq!(parse(title, ArrKind::Sonarr).revised, revised, "{title}");
        }
    }

    #[test]
    fn groups() {
        for (title, group) in [
            ("Movie.2020.1080p.BluRay.x264-SPARKS", Some("SPARKS")),
            ("Movie.2020.1080p.WEB-DL.DD5.1.H.264-NTb", Some("NTb")),
            ("Movie.2020.1080p.BluRay.x264.DTS-WiKi", Some("WiKi")),
            ("Movie.2020.1080p.BluRay.x264-NOGRP[rartv]", Some("NOGRP")),
            ("Movie.2020.BR-DISK-NOGRP", None),
            ("Movie.2020.Raw-HD-NOGRP", None),
            ("Movie.2020.720p.BluRay.x264-", None),
            ("Movie.2020.1080p.BluRay.x264", None),
            ("Spider-Man.2002", None),
            // This release name crashed the parser: the `[rartv]` check cut inside `ト`.
            (
                "[BDMV] My Calm Sailboat The Movie: You're Here『僕のしずかなヨットの旅 THE MOVIE ユアーヒアー』 Blu-ray ザ・エクストラ版",
                None,
            ),
            ("ユアーヒアー-NOGRP[rartv]", None),
        ] {
            assert_eq!(parse(title, ArrKind::Radarr).group.as_deref(), group, "{title}");
        }
    }

    #[test]
    fn enum_values_follow_the_probe() {
        let remux = Quality { source: Source::Remux, resolution: 1080 };
        assert_eq!((remux.source_value(ArrKind::Radarr), remux.modifier_value()), (9, 5));
        assert_eq!(remux.source_value(ArrKind::Sonarr), 7);
        let web = Quality { source: Source::WebDl, resolution: 720 };
        assert_eq!((web.source_value(ArrKind::Radarr), web.source_value(ArrKind::Sonarr)), (7, 3));
    }
}
