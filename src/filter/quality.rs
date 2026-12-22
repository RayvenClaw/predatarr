//! What a release title says about its quality, read the way Radarr and Sonarr read it, but only
//! where predatarr is sure (docs/specs/release-filter.md §5). Every pattern recognised here is
//! checked against the real *arr's parser in `tests/filter_corpus.rs`; anything else is `None`.

use crate::arr::ArrKind;

/// Longest title judged; longer ones parse as unknown.
pub const MAX_TITLE: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Cam,
    Telesync,
    Hdtv,
    WebDl,
    WebRip,
    Bluray,
    Remux,
    Dvd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    pub source: Source,
    /// Vertical resolution; 0 for CAM and TELESYNC, and for DVD in Radarr (Sonarr: 480), as in the *arr.
    pub resolution: u32,
}

impl Quality {
    /// The *arr's name for this quality.
    pub fn name(self, kind: ArrKind) -> &'static str {
        use Source::*;
        match (self.source, self.resolution, kind) {
            (Cam, _, _) => "CAM",
            (Telesync, _, _) => "TELESYNC",
            (Dvd, _, _) => "DVD",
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
            (Dvd, _) => 5,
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
    /// Why `quality` is unknown, for the filter's diagnostics.
    pub unparsed: Option<Unparsed>,
    /// A `PROPER`, `REPACK` or `v2`+ marker: possibly the *arr's revision upgrade.
    pub revised: bool,
    pub group: Option<String>,
}

/// Why the parser left a title's quality unknown (spec §5.2), so the diagnostics can tell which
/// pattern would decide the most releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unparsed {
    /// Over `MAX_TITLE` bytes.
    TooLong,
    ControlCharacter,
    /// A conflict marker (`UNSURE`, `UNSURE_PAIRS` joined by `-`).
    Marker(&'static str),
    /// Radarr's `R5`-style regional marker.
    Regional,
    /// A `WEB` the *arr may read as something other than WEB-DL.
    BareWeb,
    /// `4K` without `UHD` after it, or with no source and no other resolution.
    Lone4k,
    /// No source marker and no resolution.
    Nothing,
    ManyResolutions,
    ManySources,
    /// A `BD` that ends the title: Sonarr's anime rule does not read it as a source there.
    LoneBd,
    /// `BD` beside another source.
    BdBesideSource,
    /// CAM or TELESYNC: Sonarr reads them as SDTV or Unknown, Radarr with a resolution differently.
    CamOrTelesync,
    /// A Blu-ray naming a disk codec (AVC or VC-1 without an x264 encode, HEVC at 2160p without
    /// an x265 one): Radarr calls it BR-DISK, Sonarr a Blu-ray.
    BlurayDiskCodec,
    /// A source without a resolution the table pairs with it (`None`: no resolution at all).
    NotPaired(Source, Option<u32>),
}

impl std::fmt::Display for Unparsed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong => f.write_str("too_long"),
            Self::ControlCharacter => f.write_str("control_character"),
            Self::Marker(m) => write!(f, "marker:{m}"),
            Self::Regional => f.write_str("regional"),
            Self::BareWeb => f.write_str("bare_web"),
            Self::Lone4k => f.write_str("lone_4k"),
            Self::Nothing => f.write_str("no_source_no_resolution"),
            Self::ManyResolutions => f.write_str("many_resolutions"),
            Self::ManySources => f.write_str("many_sources"),
            Self::LoneBd => f.write_str("lone_bd"),
            Self::BdBesideSource => f.write_str("bd_beside_source"),
            Self::CamOrTelesync => f.write_str("cam_or_telesync"),
            Self::BlurayDiskCodec => f.write_str("bluray_disk_codec"),
            Self::NotPaired(s, Some(r)) => write!(f, "not_paired:{s:?}:{r}p"),
            Self::NotPaired(s, None) => write!(f, "not_paired:{s:?}:no_resolution"),
        }
    }
}

const RESOLUTIONS: [(&str, u32); 6] =
    [("480p", 480), ("540p", 540), ("576p", 576), ("720p", 720), ("1080p", 1080), ("2160p", 2160)];

/// The sizes the *arr reads as a resolution (spec §13 P10); every other `WIDTHxHEIGHT` is no marker to it.
const SIZES: [(&str, u32); 5] =
    [("640x480", 480), ("848x480", 480), ("1280x720", 720), ("1920x1080", 1080), ("3840x2160", 2160)];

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
    "dsrip",
    "hddvd",
    "tsrip",
    "hdtsrip",
    "pdvd",
    "netflixuhd",
    "hbomaxhd",
    "disneyhd",
    "maxdomehd",
    "xvidvd",
    "1440p",
    "fhd",
    "960p",
    "360p",
    "4kto1080p",
];
const UNSURE_PAIRS: &[(&str, &str, &str)] = &[
    ("web", "rip", "web-rip"),
    ("br", "disk", "br-disk"),
    ("raw", "hd", "raw-hd"),
    ("mpeg", "2", "mpeg-2"),
    ("hd", "dvd", "hd-dvd"),
    ("dvd", "r", "dvd-r"),
    ("dvd", "9", "dvd-9"),
    ("dvd", "5", "dvd-5"),
    ("hd", "ts", "hd-ts"),
    ("hd", "cam", "hd-cam"),
];

/// Codec names after which a bare `WEB` is the *arr's WEB-DL.
const WEB_CODECS: &[&str] = &["x264", "x265", "h264", "h265", "avc", "hevc"];

/// Tokens that may stand in front of `-GROUP` (spec §5.4).
const BEFORE_GROUP: &[&str] = &[
    "x264",
    "x265",
    "h264",
    "h265",
    "264",
    "265",
    "hevc",
    "avc",
    "xvid",
    "av1",
    "vp9",
    "10bit",
    "8bit",
    "hdr",
    "hdr10",
    "hdr10plus",
    "sdr",
    "dv",
    "atmos",
    "truehd",
    "dts",
    "ma",
    "aac",
    "ac3",
    "eac3",
    "flac",
    "opus",
    "ddp",
    "dd",
    "bluray",
    "web",
    "webrip",
    "webdl",
    "remux",
    "hdtv",
    "dl",
    "dual",
    "multi",
    "anime",
    "german",
    "subbed",
    "internal",
    "proper",
    "repack",
    "amzn",
    "mkv",
    "480p",
    "576p",
    "720p",
    "1080p",
    "2160p",
];
/// Tags a torrent site or a file adds behind the group; the *arr reads the group in front of them.
const SUFFIXES: &[&str] = &["[rartv]", "[rarbg]", "[eztv]", "[ettv]", "[cttv]", "[tgx]"];
/// File extensions the *arr reads the group through (both *arr, corpus).
const EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "avi", "m4v", "mov", "wmv", "ts", "m2ts", "nzb", "torrent", "srt", "rar", "zip", "7z", "r00", "par2",
    "sfv", "nfo", "txt", "url", "jpg", "exe", "strm", "iso", "001", "gz",
];
/// Words a poster or an indexer adds after `-GROUP`; the *arr drops them (its `CleanReleaseGroupRegex`).
/// `Obfuscation` is not one of them.
const NOT_GROUPS: &[&str] = &[
    "rp",
    "1",
    "nzbgeek",
    "obfuscated",
    "scrambled",
    "sample",
    "pre",
    "postbot",
    "xpost",
    "whiterev",
    "buymore",
    "asrequested",
    "alternativetorequested",
    "gerov",
    "z0ids3n",
    "chamele0n",
    "4p",
    "4planet",
    "altezachen",
    "repackpost",
];

/// The name without one word of [`NOT_GROUPS`] at its end: `…-GRP-xpost` is `…-GRP`.
pub(crate) fn without_poster_word(name: &str) -> &str {
    let Some((head, word)) = name.rsplit_once('-') else { return name };
    let word = word.to_ascii_lowercase();
    let rakuv = word.strip_prefix("rakuv").is_some_and(|r| r.bytes().all(|b| b.is_ascii_alphanumeric()));
    if NOT_GROUPS.contains(&word.as_str()) || rakuv { head } else { name }
}

struct Token {
    text: String,
    /// The separator right before this token (`'\0'` for the first one).
    before: char,
    /// The separator right behind it (`'\0'` for the last one).
    after: char,
}

fn is_sep(c: char) -> bool {
    matches!(c, '.' | ' ' | '-' | '[' | ']' | '(' | ')')
}

/// Split on the separators the *arr's word boundaries see. Both *arr turn `_` into a space before they
/// read a quality, so `_1080p_WEB-DL_` reads as `.1080p.WEB-DL.` (spec §13 P15).
fn tokens(title: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut before = '\0';
    let mut cur = String::new();
    for c in title.chars() {
        if is_sep(c) || c == '_' {
            if !cur.is_empty() {
                out.push(Token { text: std::mem::take(&mut cur), before, after: c });
            }
            before = c;
        } else {
            cur.extend(c.to_lowercase());
        }
    }
    if !cur.is_empty() {
        out.push(Token { text: cur, before, after: '\0' });
    }
    out
}

/// A token that starts like a resolution (`720p50`, `4320p`, `576i`) and is none this parser knows.
fn names_a_height(token: &str) -> bool {
    let digits = token.bytes().take_while(u8::is_ascii_digit).count();
    digits >= 3 && token.as_bytes().get(digits).is_some_and(|b| matches!(b, b'p' | b'i'))
}

fn resolution_of(token: &str) -> Option<u32> {
    RESOLUTIONS.iter().find(|(t, _)| *t == token).map(|(_, r)| *r)
}

pub fn parse(title: &str, kind: ArrKind) -> Parsed {
    let unreadable = if title.len() > MAX_TITLE {
        Some(Unparsed::TooLong)
    } else {
        title.chars().any(char::is_control).then_some(Unparsed::ControlCharacter)
    };
    if let Some(why) = unreadable {
        return Parsed { unparsed: Some(why), ..Parsed::default() };
    }
    let t = tokens(title);
    let (quality, unparsed) = match quality(&t, kind) {
        Ok(q) => (Some(q), None),
        Err(why) => (None, Some(why)),
    };
    Parsed { quality, unparsed, revised: revised(&t), group: group(title, kind) }
}

fn quality(t: &[Token], kind: ArrKind) -> Result<Quality, Unparsed> {
    let at = |i: usize| t.get(i).map(|x| x.text.as_str());
    let has = |w: &str| t.iter().any(|x| x.text == w);
    let pair = |a: &str, b: &str| t.windows(2).any(|w| w[0].text == a && w[1].text == b);
    if let Some(m) = t.iter().find_map(|x| UNSURE.iter().find(|u| **u == x.text)) {
        return Err(Unparsed::Marker(m));
    }
    if t.iter().any(|x| is_regional(&x.text)) {
        return Err(Unparsed::Regional);
    }
    if let Some((_, _, m)) = UNSURE_PAIRS.iter().find(|(a, b, _)| pair(a, b)) {
        return Err(Unparsed::Marker(m));
    }
    let mut sources: Vec<Source> = Vec::new();
    let mut add = |s: Source| {
        if !sources.contains(&s) {
            sources.push(s);
        }
    };
    let mut resolutions: Vec<u32> = Vec::new();
    let push = |r: u32, resolutions: &mut Vec<u32>| {
        if !resolutions.contains(&r) {
            resolutions.push(r);
        }
    };
    // How a Blu-ray is named: `BluRay` or `BD`, or `BDRip`/`BRRip`. They differ without a resolution.
    let (mut disc, mut rip) = (false, false);
    // An SD TV marker (`PDTV`, `DSR`, `SDTV`, `TVRip`) rather than `HDTV`.
    let mut tv = false;
    for (i, x) in t.iter().enumerate() {
        match x.text.as_str() {
            "remux" => add(Source::Remux),
            "bluray" => {
                add(Source::Bluray);
                disc = true;
            }
            "bdrip" | "brrip" => {
                add(Source::Bluray);
                rip = true;
            }
            // `Blu_Ray`: Radarr reads a Blu-ray, Sonarr no source (spec §13 P15).
            "blu" if x.after == '_' && at(i + 1) == Some("ray") => return Err(Unparsed::Marker("blu_ray")),
            "blu" if at(i + 1) == Some("ray") => {
                add(Source::Bluray);
                disc = true;
            }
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
                    add(Source::WebDl);
                } else {
                    return Err(Unparsed::BareWeb);
                }
            }
            // Services' own names for WEB-DL, read as such by both *arr (`AmazonSD`, `WebHD`).
            "webhd" | "amazonhd" | "amazonsd" | "ituneshd" | "netflixhd" => add(Source::WebDl),
            "webrip" => add(Source::WebRip),
            "hdtv" | "hdtvrip" => add(Source::Hdtv),
            // The *arr's SD TV markers: SDTV, or HDTV at 720p and 1080p.
            "pdtv" | "dsr" | "sdtv" | "tvrip" => {
                add(Source::Hdtv);
                tv = true;
            }
            // Radarr reads `DVD-Rip` as Unknown, Sonarr as DVD.
            "dvd" if kind == ArrKind::Radarr && at(i + 1) == Some("rip") => return Err(Unparsed::Marker("dvd-rip")),
            "dvd" | "dvdrip" => add(Source::Dvd),
            "cam" | "hdcam" | "camrip" => add(Source::Cam),
            // `TS` needs a separator behind it in the *arr: a trailing `.ts` or `TS]` is no telesync.
            "ts" if matches!(x.after, '.' | ' ' | '-') => add(Source::Telesync),
            "ts" => return Err(Unparsed::Marker("ts")),
            "telesync" | "hdts" => add(Source::Telesync),
            other => {
                // The sizes the *arr reads (`1920x1080`); any other `WIDTHxHEIGHT` is no marker to it.
                let size = SIZES.iter().find(|(s, _)| *s == other).map(|(_, r)| *r);
                if let Some(r) = size.or_else(|| resolution_of(other)) {
                    push(r, &mut resolutions);
                } else if names_a_height(other) {
                    // `720p50`, `4320p`: a resolution this table does not know. Not probed.
                    return Err(Unparsed::Marker("resolution"));
                }
            }
        }
    }
    // Remux implies Blu-ray.
    if sources.contains(&Source::Remux) {
        sources.retain(|s| *s != Source::Bluray);
    }
    // `UHD` alone is 2160p in the *arr, behind any source or none; a resolution beside it wins. So
    // does it over `4K`, which names a resolution only for a few readings this parser does not follow.
    if resolutions.is_empty() {
        if has("uhd") {
            resolutions.push(2160);
        } else if has("4k") {
            return Err(Unparsed::Lone4k);
        }
    }
    // Sonarr's anime rule and Radarr's agree: a `BD` is a Blu-ray, unless it ends the title
    // (Sonarr's pattern is `BD(?!$)`).
    if t.last().is_some_and(|x| x.text == "bd" && x.after == '\0') {
        return Err(Unparsed::LoneBd);
    }
    let bd = has("bd");
    if bd && sources.is_empty() {
        sources.push(Source::Bluray);
        disc = true;
    }
    // The last word, not counting what a poster adds behind the group (`-xpost`).
    let ends_in_mkv = t.iter().rev().find(|x| !NOT_GROUPS.contains(&x.text.as_str())).is_some_and(|x| x.text == "mkv");
    // A title that ends in `.mkv` with nothing behind it: the *arr reads the file extension.
    let extension_mkv = t.last().is_some_and(|x| x.text == "mkv" && x.before == '.' && x.after == '\0');
    if sources.is_empty() {
        // No source marker: the *arr falls back to the resolution alone (`1080p.x264` and
        // `[Group] Show - 12 (1080p)` are HDTV-1080p, `480p` SDTV), in Radarr and Sonarr alike.
        let r = match &resolutions[..] {
            [r] => Some(*r),
            [] => None,
            _ => return Err(Unparsed::ManyResolutions),
        };
        // Behind a `.mkv` extension Radarr reads WEB-DL, Sonarr HDTV, both 720p without a
        // resolution (`[Group] Show - 05 [1080p].mkv`: Radarr WEBDL-1080p, Sonarr HDTV-1080p).
        if extension_mkv {
            let source = if kind == ArrKind::Radarr { Source::WebDl } else { Source::Hdtv };
            return match r {
                None if has("x264") && !has("h264") => Ok(Quality { source: Source::Hdtv, resolution: 480 }),
                None if has("x264") => Err(Unparsed::Marker("mkv")),
                None => Ok(Quality { source, resolution: 720 }),
                Some(480 | 540 | 576) => Ok(Quality { source, resolution: 480 }),
                Some(r @ (720 | 1080 | 2160)) => Ok(Quality { source, resolution: r }),
                Some(r) => Err(Unparsed::NotPaired(source, Some(r))),
            };
        }
        // Not probed: a `.mkv` with something behind it (`.mkv-xpost`).
        if ends_in_mkv {
            return Err(Unparsed::Marker("mkv"));
        }
        // `x264` alone is SDTV in both (an `h264` beside it makes the whole title unknown).
        return match r {
            None if has("x264") && !has("h264") => Ok(Quality { source: Source::Hdtv, resolution: 480 }),
            None => Err(Unparsed::Nothing),
            Some(480 | 540 | 576) => Ok(Quality { source: Source::Hdtv, resolution: 480 }),
            Some(r @ (720 | 1080 | 2160)) => Ok(Quality { source: Source::Hdtv, resolution: r }),
            Some(r) => Err(Unparsed::NotPaired(Source::Hdtv, Some(r))),
        };
    }
    let [source] = sources[..] else { return Err(Unparsed::ManySources) };
    if bd && !matches!(source, Source::Bluray | Source::Remux) {
        return Err(Unparsed::BdBesideSource);
    }
    if disc && rip {
        return Err(Unparsed::ManySources);
    }
    let resolution = match &resolutions[..] {
        [r] => Some(*r),
        [] => None,
        _ => return Err(Unparsed::ManyResolutions),
    };
    let encoded_h264 = has("x264") || has("h264") || pair("h", "264");
    let encoded_h265 = has("x265") || has("h265") || pair("h", "265") || has("av1");
    let disk_codec = (has("avc") || has("vc1") || pair("vc", "1")) && !encoded_h264;
    // The class the *arr files an odd height under: 540p and 576p are 480p without a Blu-ray.
    let sd = |r: Option<u32>| matches!(r, None | Some(480 | 540 | 576));
    // `HR.WS.PDTV` is HDTV-720p in Sonarr, `HR.PDTV` SDTV: not followed here.
    if tv && has("hr") {
        return Err(Unparsed::Marker("hr"));
    }
    // Sonarr files a CAM or TELESYNC that shows 720p or 1080p as HDTV at that resolution (corpus:
    // `1080p.CAM`, `1080p.HDCAM`, `720p.TS`); without one it is SDTV or Unknown.
    if kind == ArrKind::Sonarr
        && matches!(source, Source::Cam | Source::Telesync)
        && let Some(r @ (720 | 1080)) = resolution
    {
        return Ok(Quality { source: Source::Hdtv, resolution: r });
    }
    let shown = match source {
        // DVD at any resolution (`720p.DVDRip`, `DVD 576p`); Radarr's DVD has none.
        Source::Dvd if has("uhd") => None,
        Source::Dvd => Some(if kind == ArrKind::Radarr { 0 } else { 480 }),
        Source::Cam | Source::Telesync if kind == ArrKind::Radarr && resolution.is_none() => Some(0),
        // Radarr names every CAM release CAM whatever resolution it shows (corpus: `1080p.CAM`,
        // `1080p.HDCAM`, `1080p.CAM.V2`). Other resolutions and TELESYNC with one stay unprobed.
        Source::Cam if kind == ArrKind::Radarr && resolution == Some(1080) => Some(0),
        Source::Telesync if kind == ArrKind::Radarr && resolution.is_none() => Some(0),
        Source::Cam | Source::Telesync => return Err(Unparsed::CamOrTelesync),
        Source::Remux => resolution.filter(|r| matches!(r, 1080 | 2160)),
        Source::Bluray if disk_codec => return Err(Unparsed::BlurayDiskCodec),
        // Radarr's BR-DISK: a 2160p Blu-ray named HEVC (or AVC) but not x265.
        Source::Bluray if resolution == Some(2160) && !rip && has("hevc") && !encoded_h265 => {
            return Err(Unparsed::BlurayDiskCodec);
        }
        // A rip without a resolution is 480p, a disc without one 720p; the *arr files a 576p rip
        // differently (Sonarr 480p, Radarr 576p), and a 576p disc as 576p.
        Source::Bluray => match (rip, resolution) {
            (true, None) => Some(480),
            (false, None) => Some(720),
            (true, Some(576)) => None,
            (_, Some(576)) => Some(576),
            (_, Some(540)) => Some(480),
            (_, r @ Some(480 | 720 | 1080 | 2160)) => r,
            _ => None,
        },
        Source::WebDl | Source::WebRip if sd(resolution) => Some(480),
        Source::WebDl | Source::WebRip => resolution.filter(|r| matches!(r, 720 | 1080 | 2160)),
        Source::Hdtv if sd(resolution) => Some(480),
        // An SD TV marker is HDTV at 720p and 1080p only (not probed at 2160p).
        Source::Hdtv if tv => resolution.filter(|r| matches!(r, 720 | 1080)),
        Source::Hdtv => resolution.filter(|r| matches!(r, 720 | 1080 | 2160)),
    };
    let Some(resolution) = shown else { return Err(Unparsed::NotPaired(source, resolution)) };
    Ok(Quality { source, resolution })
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

/// The release group, read the way both *arr read it; `None` wherever they could disagree.
fn group(title: &str, kind: ArrKind) -> Option<String> {
    // Sonarr trims the title, Radarr does not.
    if title.starts_with(char::is_whitespace) {
        return None;
    }
    if title.starts_with('[') {
        return bracket_group(title);
    }
    suffix_group(title, kind)
}

/// Words the two *arr read differently as the name of a `[group]`: they take a resolution or a
/// codec there as a group in Sonarr, not in Radarr.
fn is_technical(word: &str) -> bool {
    let w = word.to_ascii_lowercase();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let sized = w.split_once('x').is_some_and(|(a, b)| digits(a) && digits(b));
    let resolution = w.strip_suffix(['p', 'i']).is_some_and(digits);
    sized
        || resolution
        || matches!(
            w.as_str(),
            "x264"
                | "x265"
                | "h264"
                | "h265"
                | "hevc"
                | "avc"
                | "av1"
                | "aac"
                | "ac3"
                | "flac"
                | "opus"
                | "10bit"
                | "8bit"
                | "hdr"
                | "dv"
                | "bd"
                | "bdmv"
                | "iso"
                | "web"
                | "webdl"
                | "webrip"
                | "bluray"
                | "bdrip"
                | "hdtv"
                | "dvd"
                | "remux"
        )
}

/// Eight hex digits: a checksum, no group.
fn is_crc(word: &str) -> bool {
    word.len() == 8 && word.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A `[Group]` in front of the name (anime): the *arr's first group rule. Only the plain shape,
/// one bracket without a dot (a website prefix is dropped first), none behind it, a name that is
/// no quality word; the corpus shows both *arr agree there.
fn bracket_group(title: &str) -> Option<String> {
    let rest = title.strip_prefix('[')?;
    let (name, after) = rest.split_once(']')?;
    let plain = !name.is_empty()
        && name.len() <= 64
        && !name.contains(['[', '.'])
        && !name.chars().any(char::is_control)
        && !name.starts_with(char::is_whitespace)
        && !name.ends_with(char::is_whitespace)
        && !is_crc(name)
        && !name.split([' ', '-', '_']).any(is_technical);
    // `[Group][Second]` and `[Group] [Second]`: Sonarr takes both as the group, Radarr the first.
    let next = after.trim_start_matches([' ', '_', '-', '.']);
    (plain && !next.is_empty() && !next.starts_with('[')).then(|| name.to_owned())
}

/// Cut `tail` (and a separator in front of it) off the end of `s`, ignoring case.
fn cut<'a>(s: &'a str, tail: &str) -> Option<&'a str> {
    // `get`, not indexing: the cut may fall inside a multi-byte character (a Japanese title).
    let at = s.len().checked_sub(tail.len())?;
    s.get(at..).filter(|end| end.eq_ignore_ascii_case(tail)).map(|_| &s[..at])
}

/// The title without what the *arr read the group through: torrent tags, a file extension and the
/// words of `NOT_GROUPS` after a dash.
fn without_noise(title: &str) -> &str {
    let mut rest = title.trim_end();
    loop {
        let before = rest.len();
        for s in SUFFIXES {
            rest = cut(rest, s).unwrap_or(rest).trim_end();
        }
        if let Some((head, ext)) = rest.rsplit_once('.')
            && EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
        {
            rest = head;
            // `.part01.rar`
            if let Some((h, part)) = rest.rsplit_once('.')
                && part
                    .to_ascii_lowercase()
                    .strip_prefix("part")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            {
                rest = h;
            }
        }
        rest = without_poster_word(rest);
        if rest.len() == before {
            return rest;
        }
    }
}

/// `-GROUP` at the end, behind a word that is no part of a name.
fn suffix_group(title: &str, kind: ArrKind) -> Option<String> {
    let rest = without_noise(title);
    let (head, grp) = rest.rsplit_once('-')?;
    // The *arr read a number, or a CRC (eight hex digits), as no group.
    if !(2..=30).contains(&grp.len())
        || !grp.bytes().all(|b| b.is_ascii_alphanumeric())
        || grp.bytes().all(|b| b.is_ascii_digit())
        || is_crc(grp)
    {
        return None;
    }
    let lower = grp.to_ascii_lowercase();
    // The tail of a word with a dash (`WEB-DL`, `Blu-Ray`, `DTS-HD`) is no group (its lookbehind).
    if matches!(lower.as_str(), "dl" | "ray" | "hd" | "ma" | "x")
        || NOT_A_GROUP.contains(&lower.as_str())
        || (kind == ArrKind::Radarr && NOT_A_GROUP_RADARR.contains(&lower.as_str()))
    {
        return None;
    }
    let word = head.rsplit(is_sep).next()?;
    let before = word.to_ascii_lowercase();
    // `WEB-DL-DV-GRP`: the *arr read `DV-GRP`, a group of two parts, when a dash joins the word in front.
    let joined = head[..head.len() - word.len()].ends_with('-');
    let known =
        BEFORE_GROUP.contains(&before.as_str()) || (!before.is_empty() && before.bytes().all(|b| b.is_ascii_digit()));
    // ... except a resolution: `Show-05-1080p-GRP` is `GRP`.
    let resolution = resolution_of(&before).is_some_and(|r| r != 540);
    (known && (!joined || resolution)).then(|| grp.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(title: &str, kind: ArrKind) -> Option<&'static str> {
        parse(title, kind).quality.map(|q| q.name(kind))
    }

    /// Both *arr turn `_` into a space before they read a quality (spec §13 P15, recorded titles).
    #[test]
    fn underscores_separate_words_as_spaces_do() {
        for (title, quality) in [
            ("Frieren_-_05_1080p_WEB-DL_AAC2.0_H.264-GRP", "WEBDL-1080p"),
            ("Frieren_-_05_720p_HDTV_x264-GRP", "HDTV-720p"),
            ("Frieren_-_05_1080p_WEBRip_x265-GRP", "WEBRip-1080p"),
            ("Frieren_-_05_2160p_WEB_H265-GRP", "WEBDL-2160p"),
            ("Frieren_-_05_1080p_x265-GRP", "HDTV-1080p"),
            ("Frieren_-_05_HDTV-GRP", "SDTV"),
            ("Frieren_-_05_1080p_ATVP_WEB-DL_DDP5_1_Atmos_H_264-GP-TV-NLsubs-Retail", "WEBDL-1080p"),
            ("Frieren__2025__-_05_1080p___WEBDL_H264_AAC__GRP", "WEBDL-1080p"),
        ] {
            for kind in [ArrKind::Radarr, ArrKind::Sonarr] {
                assert_eq!(q(title, kind), Some(quality), "{title} ({kind:?})");
            }
        }
        // A name that is one word in the *arr's eyes still has no quality of its own.
        assert_eq!(q("Some_Show_Name_Without_Markers", ArrKind::Sonarr), None);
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
            ("Movie.2020.1080p.HDCAM.x264-GRP", Some("CAM"), Some("HDTV-1080p")),
            ("Movie.2020.1080p.CAM.V2.HEVC-GRP", Some("CAM"), Some("HDTV-1080p")),
            ("Movie.2020.720p.TS.x264-GRP", None, Some("HDTV-720p")),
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
            "Movie.2020.3D.1080p.BluRay.Half-SBS.x264-GRP",
            "Movie.2020.1080p.BluRay.WEB-DL.x264-GRP", // two sources
            "Movie.2020.720p.1080p.BluRay.x264-GRP",   // two resolutions
            "Movie.2020.R5.LiNE.XviD-GRP",
            "Movie.2020.DVD9.XviD-GRP",
            "Movie.2020.1080p.Blu_Ray.x264-GRP", // Radarr Bluray-1080p, Sonarr HDTV-1080p
            "Movie.2020.4K.x265-GRP",            // no source, no plain resolution
            "Movie.2020.XviD-GRP",               // the *arr's Unknown, which predatarr does not claim
            "Movie.2020.x264.h264-GRP",
            "Movie.2020.720p50.HDTV.x264-GRP", // a resolution this table does not know
            "Movie.2020.WEB-DL.4320p.x265-GRP",
            "Movie.2020.BDRip.576p.x264-GRP",   // Sonarr 480p, Radarr 576p
            "Movie.2020.2160p.BluRay.HEVC-GRP", // Radarr BR-DISK, Sonarr Blu-ray
            "Movie.2020.1080p.BluRay.AVC-GRP",
            "Movie.2020.1080p.mkv-xpost", // not probed behind the extension
            "Show.S01E01.720x480.H264.TS].ts",
            "Show - 03 1080p BD",                   // Sonarr's `BD(?!$)`
            "Show.S01E01.1080p.BD.WEB-DL.x264-GRP", // BD beside WEB-DL
        ] {
            assert_eq!(parse(title, ArrKind::Radarr).quality, None, "{title}");
            assert_eq!(parse(title, ArrKind::Sonarr).quality, None, "{title}");
        }
        let long = parse(&"a".repeat(MAX_TITLE + 1), ArrKind::Radarr);
        assert_eq!(long, Parsed { unparsed: Some(Unparsed::TooLong), ..Parsed::default() });
        let control = parse("Movie.2020.1080p.BluRay.x264\n-GRP", ArrKind::Radarr);
        assert_eq!(control, Parsed { unparsed: Some(Unparsed::ControlCharacter), ..Parsed::default() });
    }

    #[test]
    fn says_why_a_quality_is_unknown() {
        use ArrKind::{Radarr as R, Sonarr as S};
        let why = |t: &str, k| parse(t, k).unparsed.map(|u| u.to_string());
        for (title, kind, reason) in [
            ("Movie.2020.720p.WEB-Rip.x264-GRP", R, "marker:web-rip"),
            ("Movie.2020.DVD9.XviD-GRP", R, "marker:dvd9"),
            ("Movie.2020.R5.LiNE.XviD-GRP", R, "regional"),
            ("Movie.2020.WEB-GRP", R, "bare_web"),
            ("Movie.2020.4K.x265-GRP", R, "lone_4k"),
            ("Movie.2020.XviD-GRP", R, "no_source_no_resolution"),
            ("Movie.2020.720p.1080p.BluRay.x264-GRP", R, "many_resolutions"),
            ("Movie.2020.1080p.BluRay.WEB-DL.x264-GRP", R, "many_sources"),
            ("Show - 03 1080p BD", S, "lone_bd"),
            ("Show.S01E01.BD.1080p.WEB-DL.x264-GRP", S, "bd_beside_source"),
            ("Movie.2020.HDCAM.x264-GRP", S, "cam_or_telesync"),
            ("Movie.2020.720p.HDCAM.x264-GRP", R, "cam_or_telesync"),
            ("Movie.2020.1080p.TS.x264-GRP", R, "cam_or_telesync"),
            ("Movie.2020.2160p.HDCAM.x264-GRP", S, "cam_or_telesync"),
            ("Movie.2020.1080p.BluRay.AVC-GRP", R, "bluray_disk_codec"),
            ("Movie.2020.2160p.BluRay.HEVC-GRP", R, "bluray_disk_codec"),
            ("Movie.2020.BDRip.576p.x264-GRP", R, "not_paired:Bluray:576p"),
            ("Movie.2020.1080p.mkv-xpost", R, "marker:mkv"),
            ("Movie.2020.GMA.TS].x264-GRP", R, "marker:ts"),
        ] {
            assert_eq!(parse(title, kind).quality, None, "{title}");
            assert_eq!(why(title, kind).as_deref(), Some(reason), "{title}");
        }
        assert_eq!(why("Movie.2020.1080p.BluRay.x264-GRP", R), None);
    }

    #[test]
    fn sd_tv_dvd_and_mkv_read_as_the_arr_does() {
        use ArrKind::{Radarr as R, Sonarr as S};
        // Real Radarr 6.4 and Sonarr 4.0 (corpus, probe round 5).
        for kind in [R, S] {
            let q = |t: &str| parse(t, kind).quality.map(|q| (q.name(kind), q.resolution));
            let dvd = Some(("DVD", if kind == R { 0 } else { 480 }));
            for t in ["Show.S01E05.WS.PDTV.XviD-GRP", "Show.S01E05.DSR.XviD-GRP", "Show.S01E05.TVRip.XviD-GRP"] {
                assert_eq!(q(t), Some(("SDTV", 480)), "{t}");
            }
            assert_eq!(q("Show.S01E05.SDTV.x264-GRP"), Some(("SDTV", 480)));
            assert_eq!(q("Show.S01E05.576p.PDTV.x264-GRP"), Some(("SDTV", 480)));
            assert_eq!(q("Show.S01E05.PDTV.HDTV.x264-GRP"), Some(("SDTV", 480)));
            assert_eq!(q("Show.S01E05.720p.PDTV.x264-GRP"), Some(("HDTV-720p", 720)));
            assert_eq!(q("Show.S01E05.1080p.SDTV-GRP"), Some(("HDTV-1080p", 1080)));
            assert_eq!(q("Movie.2020.DVDRip.XviD-GRP"), dvd);
            assert_eq!(q("Movie.2020.720p.DVDRip.x264-GRP"), dvd);
            assert_eq!(q("Show.S01E05.DVD-Rip.XviD-GRP"), if kind == S { dvd } else { None }); // Radarr Unknown
            assert_eq!(q("[Grp] Show - 05 (DVD 480p) [ABCD1234]"), dvd);
            assert_eq!(q("Movie.2020.x264.mkv"), Some(("SDTV", 480)));
            // Still unknown: what the two read differently, or what was not probed.
            for t in [
                "Show.S01E05.HR.WS.PDTV.XviD-GRP", // Sonarr HDTV-720p
                "Show.S01E05.2160p.PDTV.x264-GRP",
                "Show.S01E05.DSRip.XviD-GRP",    // Sonarr Unknown
                "Show.S01E05.PDTV.WEB-DL-GRP",   // Sonarr WEB-DL
                "Show.S01E05.DVDRip.WEB-DL-GRP", // Sonarr WEB-DL
                "Show.S01E05.BluRay.DVDRip-GRP", // Sonarr DVD
                "Movie.2020.PAL.DVD-R-GRP",      // Radarr DVD-R
                "Movie.2020.UHD.DVDRip-GRP",
                "Movie.2020.1080p.mkv-xpost",
                "Movie.2020.x264.h264.mkv",
            ] {
                assert_eq!(q(t), None, "{t}");
            }
        }
        // Behind a `.mkv` extension and no source: Radarr WEB-DL, Sonarr HDTV, 720p by default.
        for (t, radarr, sonarr) in [
            ("[Grp] Show - 05 [1080p].mkv", "WEBDL-1080p", "HDTV-1080p"),
            ("[Grp] Show - 05 [540p].mkv", "WEBDL-480p", "SDTV"),
            ("[Grp] Show - 05 [2160p].mkv", "WEBDL-2160p", "HDTV-2160p"),
            ("[Grp] Show - 05 (1080p).MKV", "WEBDL-1080p", "HDTV-1080p"),
            ("[Grp] Show - 05.mkv", "WEBDL-720p", "HDTV-720p"),
            ("Movie.2020.xvid.mkv", "WEBDL-720p", "HDTV-720p"),
        ] {
            assert_eq!(parse(t, R).quality.map(|q| q.name(R)), Some(radarr), "{t}");
            assert_eq!(parse(t, S).quality.map(|q| q.name(S)), Some(sonarr), "{t}");
        }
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
            assert_eq!(q("Movie.2020.540p-GRP"), Some("SDTV"));
            assert_eq!(q("Movie.2020.576p-GRP"), Some("SDTV"));
            assert_eq!(q("Movie.2020.UHD.x265-GRP"), Some("HDTV-2160p"));
            assert_eq!(q("[SubsPlease] Show - 12 (1080p) [A1B2C3D4]"), Some("HDTV-1080p"));
            // With no resolution either, an x264 is SDTV; any other codec names no quality.
            assert_eq!(q("Movie.2020.x264-GRP"), Some("SDTV"));
            assert_eq!(q("Movie.2020.GERMAN.x264.AAC-GRP"), Some("SDTV"));
            assert_eq!(q("Movie.2020.x265-GRP"), None);
            assert_eq!(q("Movie.2020.XviD-GRP"), None);
        }
    }

    #[test]
    fn a_resolution_may_be_a_size() {
        for kind in [ArrKind::Radarr, ArrKind::Sonarr] {
            let q = |t: &str| parse(t, kind).quality.map(|q| q.name(kind));
            for (title, name) in [
                ("Show - 05 [1920x1080]", "HDTV-1080p"),
                ("Show - 05 [1920X1080]", "HDTV-1080p"),
                ("Show - 05 [3840x2160]", "HDTV-2160p"),
                ("Show - 05 [1280x720]", "HDTV-720p"),
                ("Show - 05 [848x480]", "SDTV"),
                ("Show - 05 [640x480]", "SDTV"),
                ("Show - 05 [WEB-DL 1920x1080 x264 AAC]", "WEBDL-1080p"),
                ("Show - 05 [WEB-DL 3840x2160 x265 AAC]", "WEBDL-2160p"),
                ("Show - 05 [HDTV 1280x720 x264 AAC]", "HDTV-720p"),
                ("Movie.2020.WEB-DL.1280x720.x264-GRP", "WEBDL-720p"),
                ("Movie.2020.BluRay.1280x720.x264-GRP", "Bluray-720p"),
                ("Show - 05 [BD 1920x1080 x265 FLAC]", "Bluray-1080p"),
                ("Show - 05 [1920x1080] [1080p]", "HDTV-1080p"),
                // Any other size is no marker to them.
                ("Movie.2020.WEB-DL.1920x816.x264-GRP", "WEBDL-480p"),
                ("Movie.2020.BluRay.1440x1080.x264-GRP", "Bluray-720p"),
                ("Movie.2020.BDRip.720x480.x264-GRP", "Bluray-480p"),
                ("Movie.2020.1440x1080.x264-GRP", "SDTV"),
            ] {
                assert_eq!(q(title), Some(name), "{title}");
            }
            // Without a source an odd size names nothing, and two sizes disagree.
            assert_eq!(q("Show - 05 [1920x816]"), None);
            assert_eq!(q("Show - 05 [1280x720] [1920x1080]"), None);
        }
    }

    #[test]
    fn a_source_without_a_resolution_has_a_default() {
        // Same in both *arr (corpus, round 2): the resolution the *arr files such a title under.
        for kind in [ArrKind::Radarr, ArrKind::Sonarr] {
            let q = |t: &str| parse(t, kind).quality.map(|q| q.name(kind));
            for (title, name) in [
                ("Movie.2020.HDTV.x264-GRP", "SDTV"),
                ("Movie.2020.HDTV.H.264-NGP", "SDTV"),
                ("Movie.2020.HDTVRiP.x264-TGRP", "SDTV"),
                ("Movie.2020.720p.HDTVRiP.x264-TGRP", "HDTV-720p"),
                ("Movie.2020.HDTV.576p-GRP", "SDTV"),
                ("Movie.2020.WEBRip.x264-XEN0N", "WEBRip-480p"),
                ("Movie.2020.WEB.x264-GRP", "WEBDL-480p"),
                ("Movie.2020.576p.WEBRip.x264-GRP", "WEBRip-480p"),
                ("Movie.2020.540p.NF.WEB-DL.DUAL.DDP2.0.H.264.MSubs-GRP", "WEBDL-480p"),
                ("Movie.2020.BluRay.x264-GRP", "Bluray-720p"),
                ("Movie.2020.Blu-Ray-GRP", "Bluray-720p"),
                ("Movie.2020.BDRip.x264-GAZER", "Bluray-480p"),
                ("Movie.2020.BRRip-GRP", "Bluray-480p"),
                ("Movie.2020.540p.BDRip.x264-GRP", "Bluray-480p"),
                ("Movie.2020.576p.BluRay-GRP", "Bluray-576p"),
                ("Movie.2020.BD.x264.FLAC-GRP", "Bluray-720p"),
                ("Movie.2020.BD.1080p.x264-GRP", "Bluray-1080p"),
                ("Movie.2020.BD.720p-GRP", "Bluray-720p"),
                ("Movie.2020.UHD.BluRay-GRP", "Bluray-2160p"),
                ("Movie.2020.UHD.WEB-DL.x265-GRP", "WEBDL-2160p"),
                ("Movie.2020.UHD.720p.WEB-DL.x264-GRP", "WEBDL-720p"),
                ("Movie.2020.4K.Restoration.1080p.BluRay.x265-GRP", "Bluray-1080p"),
                ("Movie.2020.4K.720p.WEB-DL.x264-GRP", "WEBDL-720p"),
                ("Movie.2020.1080p.AmazonHD.x264-GRP", "WEBDL-1080p"),
                ("Movie.2020.AmazonSD.AVC-GRP", "WEBDL-480p"),
                ("Movie.2020.German.AC3.DL.1080p.WebHD.x265-GRP", "WEBDL-1080p"),
                // No codec is no disk (the corpus has a FLAC, a DTS-HD and a bare BluRay).
                ("Movie.2020.1080p.BluRay.DTS-HD.MA.5.1-GRP", "Bluray-1080p"),
                ("Movie.2020.1080p.BluRay.FLAC-GRP", "Bluray-1080p"),
                ("Movie.2020.1080p.BluRay-GRP", "Bluray-1080p"),
                ("Movie.2020.1080p.BluRay.AVC.x264-GRP", "Bluray-1080p"),
                ("Movie.2020.2160p.BluRay.HEVC.x265-GRP", "Bluray-2160p"),
                ("Movie.2020.1080p.BluRay.HEVC-GRP", "Bluray-1080p"),
                ("Movie.2020.2160p.BDRip.HEVC-GRP", "Bluray-2160p"),
            ] {
                assert_eq!(q(title), Some(name), "{title}");
            }
        }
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
            // The words a poster adds behind the group, and the file's extension, are no group.
            ("Show.S01E05.1080p.WEB.h264-GRP-xpost", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP-OBFUSCATED", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP-xpost-xpost", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP.mkv-xpost", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP-Rakuvfinhia", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP[TGx].mkv", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP.part01.rar", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP-Obfuscation", None),
            ("Show.S01E05.1080p.WEB.h264-GRP-GER", None),
            ("Show.S01E05.1080p.WEB.h264-123", None),
            ("Show.S01E05.1080p.WEB.h264-F59F402D", None),
            ("Show.S01E05.1080p.WEB.h264-f59f402d", None),
            ("Show.S01E05.1080p.WEB.h264-F59F402", Some("F59F402")),
            ("Show.S01E05.1080p.WEB.h264-ABCDEFGH", Some("ABCDEFGH")),
            ("Show - 05-1080p-GRP", Some("GRP")),
            ("Show.S01E05.1080p-HDR-GRP", None),
            ("Show.S01E05.2160p.WEB-DL-DV-GRP", None),
            ("Show.S01E05.WEB-DL.mkv", None),
            ("Show.S01E05.1080p.WEB.h264.GRP", None),
            ("Show.S01E05.1080p.AV1-GRP", Some("GRP")),
            ("Show.S01E05.1080p-GRP", Some("GRP")),
            ("Show.S01E05.German.DL-GRP", Some("GRP")),
            // `[Group]` in front (anime): both *arr read it, behind a dash or not.
            ("[SubsPlease] Show - 12 (1080p) [A1B2C3D4]", Some("SubsPlease")),
            ("[Anime Time] Show - 09 [1080p][HEVC 10bit x265][AAC][Eng Sub]", Some("Anime Time")),
            ("[Another_Crew]_Show_-_17_[05-07_01-20-00]", Some("Another_Crew")),
            ("[Group]Show.S01E05.1080p.WEB.H264-GRP", Some("Group")),
            ("[Group] Show - 05 1080p WEB-DL x264-GRP", Some("Group")),
            ("[Group] Show - 05 [1080p].mkv-xpost", Some("Group")),
            ("[Dae-P9] Show - S01E09 (BDRip 1080p HEVC FLAC AAC) [549B8AA5]", Some("Dae-P9")),
            ("[Nep.Blanc] Show 01", None),
            ("[Group][Second] Show - 05", None),
            ("[Group] [Second] Show - 05", None),
            ("[1080p] Show - 05", None),
            ("[x264] Show - 05", None),
            ("[ Spaced ] Show - 05 [1080p]", None),
            (" [Group] Show - 05 [1080p]", None),
            ("[Group]", None),
        ] {
            assert_eq!(parse(title, ArrKind::Radarr).group.as_deref(), group, "{title} (Radarr)");
            assert_eq!(parse(title, ArrKind::Sonarr).group.as_deref(), group, "{title} (Sonarr)");
        }
        // Radarr refuses language words as a group, Sonarr takes them.
        let g = |t: &str, k| parse(t, k).group;
        assert_eq!(g("Show.S01E05.1080p.WEB.h264-GER", ArrKind::Radarr), None);
        assert_eq!(g("Show.S01E05.1080p.WEB.h264-GER", ArrKind::Sonarr).as_deref(), Some("GER"));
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
