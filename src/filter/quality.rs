//! What a release title says about its quality, read with Radarr's and Sonarr's own rules, so the
//! filter judges the quality the *arr will see (docs/specs/release-filter.md §5). This ports their
//! `QualityParser` as it was in Radarr 5.0 to 7.1 and Sonarr 4.0.0 to 4.0.20. A title that the versions
//! the *arr may have read differently is `None`, and so is their `Unknown`: a newer version may know a
//! marker these do not. `tests/filter_corpus.rs` checks the answers against the real ones.
//!
//! The patterns and rules are those of Sonarr and Radarr, Copyright 2010-2025 their contributors,
//! GPL-3.0 (THIRD-PARTY.md).

use std::sync::{LazyLock, OnceLock};

use fancy_regex::Regex;

use super::{Version, title};
use crate::arr::MainKind;

/// Longest title judged; longer ones parse as unknown.
pub const MAX_TITLE: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Workprint,
    Cam,
    Telesync,
    Telecine,
    /// `DVDSCR`.
    Screener,
    /// `R5` and the like.
    Regional,
    Dvd,
    /// A DVD image (`DVD-R`, `DVD9`).
    DvdR,
    Hdtv,
    /// An untouched HDTV recording.
    RawHd,
    WebDl,
    WebRip,
    Bluray,
    /// A Blu-ray image.
    BrDisk,
    Remux,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality {
    pub source: Source,
    /// Vertical resolution as the *arr files it: 0 for a CAM, and for a DVD in Radarr (Sonarr: 480).
    pub resolution: u32,
}

impl Quality {
    /// The *arr's name for this quality.
    pub fn name(self, kind: MainKind) -> &'static str {
        use Source::*;
        match (self.source, self.resolution, kind) {
            (Workprint, _, _) => "WORKPRINT",
            (Cam, _, _) => "CAM",
            (Telesync, _, _) => "TELESYNC",
            (Telecine, _, _) => "TELECINE",
            (Screener, _, _) => "DVDSCR",
            (Regional, _, _) => "REGIONAL",
            (Dvd, _, _) => "DVD",
            (DvdR, _, _) => "DVD-R",
            (RawHd, _, _) => "Raw-HD",
            (BrDisk, _, _) => "BR-DISK",
            (Remux, 1080, MainKind::Radarr) => "Remux-1080p",
            (Remux, _, MainKind::Radarr) => "Remux-2160p",
            (Remux, 1080, MainKind::Sonarr) => "Bluray-1080p Remux",
            (Remux, _, MainKind::Sonarr) => "Bluray-2160p Remux",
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
            (Hdtv, 480, _) => "SDTV",
            (Hdtv, 720, _) => "HDTV-720p",
            (Hdtv, 1080, _) => "HDTV-1080p",
            (Hdtv, _, _) => "HDTV-2160p",
        }
    }

    /// The value of the *arr's `SourceSpecification` enum for this quality (spec §13 P4).
    pub fn source_value(self, kind: MainKind) -> i64 {
        use Source::*;
        match (self.source, kind) {
            (Cam, _) => 1,
            (Telesync, _) => 2,
            (Telecine, _) => 3,
            (Workprint, _) => 4,
            (Dvd | DvdR | Screener | Regional, _) => 5,
            (Hdtv | RawHd, MainKind::Radarr) => 6,
            (WebDl, MainKind::Radarr) => 7,
            (WebRip, MainKind::Radarr) => 8,
            (Bluray | BrDisk | Remux, MainKind::Radarr) => 9,
            (Hdtv, MainKind::Sonarr) => 1,
            (RawHd, MainKind::Sonarr) => 2,
            (WebDl, MainKind::Sonarr) => 3,
            (WebRip, MainKind::Sonarr) => 4,
            (Bluray | BrDisk, MainKind::Sonarr) => 6,
            (Remux, MainKind::Sonarr) => 7,
        }
    }

    /// Radarr's `QualityModifierSpecification` value (0: none).
    pub fn modifier_value(self) -> i64 {
        match self.source {
            Source::Regional => 1,
            Source::Screener => 2,
            Source::RawHd => 3,
            Source::BrDisk => 4,
            // Radarr files a DVD image as the remux of a DVD.
            Source::Remux | Source::DvdR => 5,
            _ => 0,
        }
    }
}

/// What predatarr could read from a title. `None` means unknown, never "absent".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    pub quality: Option<Quality>,
    /// Why `quality` is unknown, for the filter's diagnostics.
    pub unparsed: Option<Unparsed>,
    /// A `PROPER`, `REPACK`, `REAL` or `v2`+ marker: possibly the *arr's revision upgrade.
    pub revised: bool,
    /// The release group ([`title::group`]): "" when the *arr reads none.
    pub group: Option<String>,
}

/// Why the parser left a title's quality unknown (spec §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unparsed {
    /// Over `MAX_TITLE` bytes.
    TooLong,
    ControlCharacter,
    /// A character .NET reads as another kind than Rust ([`title::unreadable`]).
    OddCharacter,
    /// A name written backwards.
    Reversed,
    /// No source and no resolution the *arr knows: its `Unknown`, which predatarr does not claim.
    Nothing,
    /// The versions the *arr may have read the title differently.
    VersionsDiffer,
}

impl Unparsed {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TooLong => "too_long",
            Self::ControlCharacter => "control_character",
            Self::OddCharacter => "odd_character",
            Self::Reversed => "reversed",
            Self::Nothing => "no_source_no_resolution",
            Self::VersionsDiffer => "versions_differ",
        }
    }
}

/// The patterns of a parser changed four times among the supported versions; a pattern below has the
/// parts of a later generation as `<<generation:part>>`. The versions are the oldest each was seen in.
///
/// | | Radarr | Sonarr |
/// |---|---|---|
/// | 0 | 5.0.3 | 4.0.0 |
/// | 1 | 5.14: `WEB.AVC`, `480i`, `Hybrid-Remux`, a remux without a source | 4.0.5: `480i`, a remux without a source |
/// | 2 | 5.28: `Hybrid.WEB`, `UHDBDRip`, `[4K]` | 4.0.9: `WEB.AVC` |
/// | 3 | 7.1: H.266 | 4.0.15: `Hybrid-Remux`, `Bluray-576p` |
const GENERATIONS: usize = 4;

/// The first version seen with each later generation.
const SINCE: [[Version; GENERATIONS - 1]; 2] =
    [[[5, 14, 0, 9383], [5, 28, 0, 10274], [7, 1, 2, 11103]], [[4, 0, 5, 1710], [4, 0, 9, 2244], [4, 0, 15, 2941]]];

/// The generation of a version, the oldest when it is not known.
fn generation(kind: MainKind, version: Option<Version>) -> usize {
    let since = &SINCE[usize::from(kind == MainKind::Sonarr)];
    version.map_or(0, |v| since.iter().filter(|s| v >= **s).count())
}

/// A title without one of these reads the same in every generation.
const CHANGED: &[&str] = &[
    "avc",
    "hevc",
    "480i",
    "hybrid",
    "remux",
    "german",
    "telesynch",
    "newcam",
    "complete",
    "disc",
    "disk",
    "dvdrip",
    "uhdbdrip",
    "[4k]",
    "266",
    "576p",
];

/// The patterns that changed, for one *arr and generation.
struct Patterns {
    source: Regex,
    resolution: Regex,
    uhd: Regex,
    remux: Regex,
    /// Group 1 is x264, group 2 XviD or DivX.
    codec: Regex,
}

// The *arr's patterns with their group names. Lookarounds are left out and checked in the code (or
// written as plain matches where only the match counts): the regex crate's fast engines run the rest.
const RADARR: [&str; 5] = [
    concat!(
        r"(?i)\b(?:(?<bluray>M?Blu[-_. ]?Ray|HD[-_. ]?DVD|BD|UHD2?BD|BDISO|BDMux|BD25|BD50|BR[-_. ]?DISK)|",
        r"(?<webdl>WEB[-_. ]?DL(?:mux)?|AmazonHD|AmazonSD|iTunesHD|MaxdomeHD|NetflixU?HD|WebHD|HBOMaxHD|DisneyHD|",
        r"[. ]WEB[. ](?:[xh][ .]?26[45<<3:6>>]|<<1:AVC|HEVC|>>DDP?5[. ]1)|[. ](?-i:WEB)$|",
        r"\d{3,4}0p[-. ]<<2:(?:Hybrid[-_. ]?)?>>WEB[-. ]|[-. ]WEB[-. ]\d{3,4}0p|\b\s/\sWEB\s/\s\b|",
        r"(?:AMZN|NF|DP)[. -]WEB[. -])|(?<webrip>WebRip|Web-Rip|WEBMux)|(?<hdtv>HDTV)|",
        r"(?<bdrip>BDRip|BDLight<<2:|HD[-_. ]?DVDRip|UHDBDRip>>)|(?<brrip>BRRip)|(?<dvdr>\d?x?M?DVD-?[R59])|",
        r"(?<dvd>DVD|DVDRip|xvidvd)|(?<dsr>WS[-_. ]DSR|DSR)|(?<regional>R[0-9]|REGIONAL)|",
        r"(?<scr>SCR|SCREENER|DVDSCR|DVDSCREENER)|(?<ts>TS[-_. ]|TELESYNC<<1:H?>>|HD-TS|HDTS|PDVD|TSRip|HDTSRip)|",
        r"(?<tc>TC|TELECINE|HD-TC|HDTC)|(?<cam>CAMRIP|<<1:(?:NEW)?>>CAM|HD-?CAM(?:Rip)?|HQCAM)|(?<wp>WORKPRINT|WP)|",
        r"(?<pdtv>PDTV)|(?<sdtv>SDTV)|(?<tvrip>TVRip))(?:\b|$|[ .])"
    ),
    concat!(
        r"(?i)\b(?:(360p)|(480p|<<1:480i|>>640x480|848x480)|(540p)|(576p)|(720p|1280x720|960p)|",
        r"(1080p|1920x1080|1440p|FHD|1080i|4kto1080p)|(2160p|3840x2160|",
        r"4k[-_. ](?:UHD|HEVC|BD|H\.?26[5<<3:6>>])|(?:UHD|HEVC|BD|H\.?26[5<<3:6>>])[-_. ]4k))\b"
    ),
    r"(?i)\bUHD\b<<2:|\[4K\]>>",
    r"(?i)(?:[_. \[]|\d{4}p-<<1:|\bHybrid->>)(?:(?:BD|UHD)[-_. ]?)?Remux\b|Remux[_. ]\d{4}p",
    r"(?i)\b(?:(x264)|h264|XvidHD|(X-?vid|divx))\b",
];
const SONARR: [&str; 5] = [
    concat!(
        r"(?i)\b(?:(?<bluray>BluRay|Blu-Ray|HD-?DVD|BDMux|BD)|",
        r"(?<webdl>WEB[-_. ]DL(?:mux)?|WEBDL|AmazonHD|AmazonSD|iTunesHD|MaxdomeHD|NetflixU?HD|WebHD|HBOMaxHD|DisneyHD|",
        r"[. ]WEB[. ](?:[xh][ .]?26[45]|<<2:AVC|HEVC|>>DDP?5[. ]1)|[. ](?-i:WEB)$|",
        r"(?:720|1080|2160)p[-. ]WEB[-. ]|[-. ]WEB[-. ](?:720|1080|2160)p|\b\s/\sWEB\s/\s\b|",
        r"(?:AMZN|NF|DP)[. -]WEB[. -])|(?<webrip>WebRip|Web-Rip|WEBMux)|(?<hdtv>HDTV)|",
        r"(?<bdrip>BDRip|BDLight)|(?<brrip>BRRip)|(?<dvd>DVD|DVDRip|NTSC|PAL|xvidvd)|",
        r"(?<dsr>WS[-_. ]DSR|DSR)|(?<pdtv>PDTV)|(?<sdtv>SDTV)|(?<tvrip>TVRip))(?:\b|$|[ .])"
    ),
    concat!(
        r"(?i)\b(?:(360p)|(480p|<<1:480i|>>640x480|848x480)|(540p)|(576p)|(720p|1280x720|960p)|",
        r"(1080p|1920x1080|1440p|FHD|1080i|4kto1080p)|(2160p|3840x2160|",
        r"4k[-_. ](?:UHD|HEVC|BD|H265)|(?:UHD|HEVC|BD|H265)[-_. ]4k))\b"
    ),
    r"(?i)\bUHD\b|\[4K\]",
    r"(?i)(?:[_. ]|\d{4}p-<<3:|\bHybrid->>)(?:(?:BD|UHD)[-_. ]?)?Remux\b|Remux[_. ]\d{4}p",
    r"(?i)\b(?:(x264)|h264|XvidHD|(Xvid|divx))\b",
];

/// The groups of the source patterns, by what the *arr makes of them.
const MARKERS: &[(&str, Marker)] = &[
    ("bluray", Marker::Bluray),
    ("webdl", Marker::WebDl),
    ("webrip", Marker::WebRip),
    ("hdtv", Marker::Hdtv),
    ("bdrip", Marker::Rip),
    ("brrip", Marker::Rip),
    ("dvdr", Marker::DvdR),
    ("dvd", Marker::Dvd),
    ("dsr", Marker::Tv),
    ("pdtv", Marker::Tv),
    ("sdtv", Marker::Tv),
    ("tvrip", Marker::Tv),
    ("regional", Marker::Regional),
    ("scr", Marker::Screener),
    ("ts", Marker::Telesync),
    ("tc", Marker::Telecine),
    ("cam", Marker::Cam),
    ("wp", Marker::Workprint),
];

#[derive(Clone, Copy)]
enum Marker {
    Bluray,
    WebDl,
    WebRip,
    Hdtv,
    /// `BDRip`, `BRRip`: a Blu-ray, but 480p where a disc is 720p.
    Rip,
    Dvd,
    DvdR,
    /// An SD TV marker rather than `HDTV`.
    Tv,
    Regional,
    Screener,
    Telesync,
    Telecine,
    Cam,
    Workprint,
}

fn re(src: &str) -> Regex {
    Regex::new(src).expect("quality pattern compiles")
}

/// The pattern as `generation` has it.
fn of_generation(src: &str, generation: usize) -> Regex {
    let mut out = String::with_capacity(src.len());
    let mut parts = src.split("<<");
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let (since, rest) = part.split_once(':').expect("a generation");
        let (added, rest) = rest.split_once(">>").expect("the end of the part");
        if generation >= since.parse().expect("a number") {
            out.push_str(added);
        }
        out.push_str(rest);
    }
    re(&out)
}

/// The patterns of `kind` in `generation`, compiled when a title first needs them.
fn patterns(kind: MainKind, generation: usize) -> &'static Patterns {
    static SETS: [[OnceLock<Patterns>; GENERATIONS]; 2] = [const { [const { OnceLock::new() }; GENERATIONS] }; 2];
    let (set, src) = match kind {
        MainKind::Radarr => (&SETS[0], &RADARR),
        MainKind::Sonarr => (&SETS[1], &SONARR),
    };
    set[generation].get_or_init(|| {
        let [source, resolution, uhd, remux, codec] = src.map(|p| of_generation(p, generation));
        Patterns { source, resolution, uhd, remux, codec }
    })
}

// The patterns no generation changed.
static RAW_HD: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bRaw[-_. ]?HD\b"));
/// Case-sensitive, as in the *arr.
static MPEG2: LazyLock<Regex> = LazyLock::new(|| re(r"\bMPEG[-_. ]?2\b"));
static HIGH_DEF_PDTV: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)hr[-_. ]ws"));
static ANIME_BLURAY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)bd(?:720|1080|2160)|[-_. (\[]bd[-_. )\]]"));
static ANIME_WEB: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\[WEB\]|[\[(]WEB[ .]"));
/// Group 1 is an HD TV, else an SD TV.
static OTHER_TV: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(HD[-_. ]TV)|SD[-_. ]TV"));

/// The patterns are fixed and without lookarounds, so an error cannot come of a title.
fn is_match(r: &Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}

/// A title as every supported version reads it.
pub fn parse(title: &str, kind: MainKind) -> Parsed {
    parse_since(title, kind, None)
}

/// A title as `version` and every later one read it.
pub fn parse_since(title: &str, kind: MainKind, version: Option<Version>) -> Parsed {
    if let Some(why) = title::unreadable(title) {
        return Parsed { unparsed: Some(why), ..Parsed::default() };
    }
    let (quality, unparsed) = match quality(title, kind, generation(kind, version)) {
        Ok(q) => (Some(q), None),
        Err(why) => (None, Some(why)),
    };
    Parsed { quality, unparsed, revised: revised(title.trim(), kind), group: title::group(title, kind) }
}

/// `QualityParser.ParseQuality`, where the generations from `oldest` on answer the same.
fn quality(title: &str, kind: MainKind, oldest: usize) -> Result<Quality, Unparsed> {
    let title = title.trim();
    let name = title.replace('_', " ");
    let name = name.trim();
    let lower = name.to_lowercase();
    let read = |generation| by_name(title, name, &lower, kind, generation).or_else(|| by_extension(title, kind));
    let newest = read(GENERATIONS - 1);
    if CHANGED.iter().any(|w| lower.contains(w)) && (oldest..GENERATIONS - 1).any(|g| read(g) != newest) {
        return Err(Unparsed::VersionsDiffer);
    }
    newest.ok_or(Unparsed::Nothing)
}

/// The last source marker of the name, which is the one the *arr goes by.
fn last_marker(p: &Patterns, name: &str, kind: MainKind) -> Option<Marker> {
    let mut last = None;
    let mut from = 0;
    while let Ok(Some(c)) = p.source.captures_from_pos(name, from) {
        let m = c.get(0).expect("the whole match");
        let marker = MARKERS.iter().find(|(group, _)| c.name(group).is_some()).map(|(_, marker)| *marker);
        let (text, rest) = (m.as_str(), &name[m.end()..]);
        let starts = |s: &str, with: &str| s.get(..with.len()).is_some_and(|s| s.eq_ignore_ascii_case(with));
        // The lookaheads `BD(?!$)`, Radarr's `DVD(?!-R)`, and the `(?!Rip)` behind `AMZN.WEB-` (which
        // also takes a second separator, and then no `Rip` can follow).
        let refused = match marker {
            Some(Marker::Bluray) => rest.is_empty() && text.eq_ignore_ascii_case("bd"),
            Some(Marker::Dvd) => kind == MainKind::Radarr && text.eq_ignore_ascii_case("dvd") && starts(rest, "-r"),
            Some(Marker::WebDl) => {
                starts(rest, "rip")
                    && ["amzn", "nf", "dp"].iter().any(|s| starts(text, s) && text.len() == s.len() + "-web-".len())
            }
            _ => false,
        };
        if refused {
            from = m.start() + name[m.start()..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        last = marker;
        from = m.end();
    }
    last
}

/// `ParseResolution`: the first resolution of the name, else `UHD`.
fn resolution(p: &Patterns, name: &str) -> Option<u32> {
    let named = p.resolution.captures(name).ok().flatten();
    named
        .and_then(|c| [360, 480, 540, 576, 720, 1080, 2160].into_iter().zip(1..).find(|(_, g)| c.get(*g).is_some()))
        .map(|(r, _)| r)
        .or_else(|| is_match(&p.uhd, name).then_some(2160))
}

/// Radarr's `GermanRemuxRegex`: German, a disc's codec and `BluRay` behind a year.
fn german_remux(name: &str, lower: &str) -> bool {
    static CODEC: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i)\d{4}.*German.*\b(?:AVC|HEVC|VC[-_. ]?1|MVC|MPEG[-_. ]?2)"));
    static BLURAY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\d{4}.*German.*Blu-?ray"));
    lower.contains("german") && is_match(&CODEC, name) && is_match(&BLURAY, name)
}

/// Radarr's `BRDISKRegex`, one pattern of a dozen nested lookarounds, taken apart: a name for a disk
/// image and none of the words of an encode or a remux.
fn is_disk(name: &str, lower: &str, generation: usize) -> bool {
    static ENCODE: [LazyLock<Regex>; 2] = [
        LazyLock::new(|| re(r"(?i)\b(?:BDRip|720p|MKV|XviD|WMV|d3g|(?:BD)?REMUX|[xh][-_. ]?26[45]|German.*[DM]L)\b")),
        LazyLock::new(|| re(r"(?i)\d{4}\b.*German.*\b(?:AVC|HEVC|VC[-_. ]?1|MVC|MPEG[-_. ]?2)\b")),
    ];
    static H266: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b[xh][-_. ]?266\b"));
    static DVD: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bDVD\b"));
    static DISC: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:Blu[-_. ]?ray|BD|HD[-_. ]?DVD)\b"));
    static CODEC: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:AVC|HEVC|VC[-_. ]?1|MVC|MPEG[-_. ]?2|BDMV|ISO)\b"));
    static COMPLETE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:COMPLETE|Dis[ck]\b)"));
    static ANY_DISC: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)Blu[-_. ]?ray|HD[-_. ]?DVD"));
    static IMAGE: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i)\b(?:3D[-_. ]?BD|BR[-_. ]?DISK|Full[-_. ]?Blu[-_. ]?ray)"));
    static SIZE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:BD|UHD)[-_. ]?(?:25|50|66|100|ISO)"));

    // Two of the lookarounds are anchored to a word at the very start.
    let word_first = name.starts_with(|c: char| c.is_alphanumeric());
    // A `DVD` that is not the end of `HD-DVD`.
    let dvd = DVD.find_iter(name).flatten().any(|m| {
        let before = &lower[..m.start()];
        !before.strip_suffix(['.', '_', ' ', '-']).is_some_and(|b| b.ends_with("hd"))
    });
    let encode = dvd
        || ENCODE.iter().any(|r| is_match(r, name))
        || (generation >= 3 && is_match(&H266, name))
        || (word_first && lower.contains("1080p") && lower.contains("hevc"));
    !encode
        && ((is_match(&DISC, name) && is_match(&CODEC, name))
            || ((generation >= 1 || word_first) && is_match(&COMPLETE, name) && is_match(&ANY_DISC, name))
            || is_match(&IMAGE, name)
            || (word_first && is_match(&SIZE, name)))
}

/// `QualityParser.ParseQualityName` of one generation, `None` for its `Unknown`. `title` is the name
/// before `_` became a space, `lower` the name in lower case.
fn by_name(title: &str, name: &str, lower: &str, kind: MainKind, generation: usize) -> Option<Quality> {
    use Source::*;
    let p = patterns(kind, generation);
    let radarr = kind == MainKind::Radarr;
    let is = |source, resolution| Some(Quality { source, resolution });
    let dvd = is(Dvd, if radarr { 0 } else { 480 });
    let disk = || radarr && is_disk(name, lower, generation);
    if lower.contains("raw") && is_match(&RAW_HD, name) && !disk() {
        return is(RawHd, 1080);
    }
    let resolution = resolution(p, name);
    let hd = resolution.filter(|r| *r >= 720);
    let remux = (lower.contains("remux") && is_match(&p.remux, name)) || (radarr && german_remux(name, lower));
    let codec = p.codec.captures(name).ok().flatten();
    let codec = |group| codec.as_ref().is_some_and(|c| c.get(group).is_some());
    let (x264, xvid) = (codec(1), codec(2));

    match last_marker(p, name, kind) {
        Some(Marker::Bluray) if disk() => return is(BrDisk, 1080),
        Some(Marker::Bluray) if xvid => return is(Bluray, 480),
        Some(Marker::Bluray) => {
            return match resolution {
                Some(r @ (1080 | 2160)) => is(if remux { Remux } else { Bluray }, r),
                Some(720) => is(Bluray, 720),
                Some(576) if radarr || generation >= 3 => is(Bluray, 576),
                Some(_) => is(Bluray, 480),
                None if remux => is(Remux, 1080),
                None => is(Bluray, 720),
            };
        }
        Some(Marker::Rip) => {
            return is(
                Bluray,
                match resolution {
                    Some(r @ (720 | 1080 | 2160)) => r,
                    Some(576) if radarr => 576,
                    _ => 480,
                },
            );
        }
        Some(Marker::WebDl) => return is(WebDl, hd.unwrap_or(if title.contains("[WEBDL]") { 720 } else { 480 })),
        Some(Marker::WebRip) => return is(WebRip, hd.unwrap_or(480)),
        Some(Marker::Hdtv) if is_match(&MPEG2, name) => return is(RawHd, 1080),
        Some(Marker::Hdtv) => return is(Hdtv, hd.unwrap_or(if title.contains("[HDTV]") { 720 } else { 480 })),
        Some(Marker::Tv) => {
            let named = |r: u32, text: &str| resolution == Some(r) || lower.contains(text);
            return is(
                Hdtv,
                match () {
                    () if named(1080, "1080p") => 1080,
                    () if named(720, "720p") || is_match(&HIGH_DEF_PDTV, name) => 720,
                    () => 480,
                },
            );
        }
        Some(Marker::Dvd) => return dvd,
        Some(Marker::DvdR) => return is(DvdR, 480),
        Some(Marker::Regional) => return is(Regional, 480),
        Some(Marker::Screener) => return is(Screener, 480),
        Some(Marker::Telesync) => return is(Telesync, resolution.unwrap_or(0)),
        Some(Marker::Telecine) => return is(Telecine, 0),
        Some(Marker::Cam) => return is(Cam, 0),
        Some(Marker::Workprint) => return is(Workprint, 0),
        None => {}
    }

    // Without a source: a remux, then the ways anime names one.
    if remux && generation >= 1 {
        match resolution {
            Some(r @ (480 | 720)) => return is(Bluray, r),
            Some(r @ (1080 | 2160)) => return is(Remux, r),
            _ => {}
        }
    }
    let named = |r: u32| match r {
        480 => matches!(resolution, Some(360 | 480 | 540 | 576)) || lower.contains("480p"),
        1080 => resolution == Some(1080) || lower.contains("1080p"),
        _ => resolution == Some(2160) || lower.contains("2160p"),
    };
    let shown = [480, 1080, 2160].into_iter().find(|r| named(*r));
    if is_match(&ANIME_BLURAY, name) {
        return match shown {
            Some(480) => dvd,
            Some(r) => is(if remux { Remux } else { Bluray }, r),
            None if remux && resolution != Some(720) => is(Remux, 1080),
            None => is(Bluray, 720),
        };
    }
    if is_match(&ANIME_WEB, name) {
        return is(WebDl, shown.unwrap_or(720));
    }

    // The resolution alone, with the source a file extension stands for.
    if let Some(r) = resolution {
        let r = if r < 720 { 480 } else { r };
        if remux {
            return (r > 720).then_some(Quality { source: Remux, resolution: r });
        }
        return match by_extension(title, kind).map(|q| q.source) {
            None => is(Hdtv, r),
            Some(Dvd) if radarr || r == 480 => dvd,
            Some(Dvd) => is(Bluray, r),
            Some(source) => is(source, r),
        };
    }
    if x264 {
        return is(Hdtv, 480);
    }
    // What the patterns above miss because it is joined to another word.
    for (size, r) in [("848x480", 480), ("1280x720", 720), ("1920x1080", 1080)] {
        if lower.contains(size) && (radarr || r != 480 || name.contains(size)) {
            return match r {
                480 if name.contains("dvd") => dvd,
                _ => is(if lower.contains("bluray") { Bluray } else { Hdtv }, r),
            };
        }
    }
    if let Some((_, r)) = [("bluray720p", 720), ("bluray1080p", 1080), ("bluray2160p", 2160)]
        .into_iter()
        .find(|(text, _)| lower.contains(text))
    {
        return is(Bluray, r);
    }
    let tv = OTHER_TV.captures(name).ok().flatten()?;
    is(Hdtv, if tv.get(1).is_some() { 720 } else { 480 })
}

/// `MediaFileExtensions.GetQualityForExtension`: what the *arr takes a file for by its extension.
pub(super) fn by_extension(title: &str, kind: MainKind) -> Option<Quality> {
    use Source::*;
    let (_, extension) = title.rsplit_once('.')?;
    let (source, resolution) = match (extension.to_ascii_lowercase().as_str(), kind) {
        ("mkv" | "mk3d", MainKind::Radarr) => (WebDl, 720),
        ("mkv" | "ts" | "wtv", MainKind::Sonarr) => (Hdtv, 720),
        ("m2ts", _) => (Bluray, 720),
        ("img" | "iso" | "vob", MainKind::Radarr) => (Dvd, 0),
        ("img" | "iso" | "vob", MainKind::Sonarr) => (Dvd, 480),
        ("ts" | "wtv", MainKind::Radarr) => (Hdtv, 480),
        (e, _) if SD_EXTENSIONS.contains(&e) => (Hdtv, 480),
        _ => return None,
    };
    Some(Quality { source, resolution })
}

const SD_EXTENSIONS: &[&str] = &[
    "m4v", "3gp", "nsv", "ty", "strm", "rm", "rmvb", "m3u", "ifo", "mov", "qt", "divx", "xvid", "bivx", "nrg", "pva",
    "wmv", "asf", "asx", "ogm", "ogv", "m2v", "avi", "bin", "dat", "dvr-ms", "mpg", "mpeg", "mp4", "avc", "vp3",
    "svq3", "nuv", "viv", "dv", "fli", "flv", "wpl",
];

/// A marker that any version reads as a revision above the first (`ParseQualityModifiers`): the
/// upgrade rule then keeps the release (spec §5.4).
fn revised(title: &str, kind: MainKind) -> bool {
    static REVISION: LazyLock<Regex> = LazyLock::new(|| {
        re(r"(?i)\bproper\b|\b(?:repack|rerip)\d?\b|(?:repack|rerip)[2-9]|\d[-._ ]?v[2-9][-._ ]|\[v[2-9]\]")
    });
    /// `1080p.v2` at the end of a name, Sonarr's alone.
    static BEHIND_A_RESOLUTION: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:480|576|720|1080|2160)p[._ ]v[2-9]"));
    /// Case-sensitive, as in the *arr.
    static REAL: LazyLock<Regex> = LazyLock::new(|| re(r"\bREAL\b"));
    let name = title.replace('_', " ");
    is_match(&REVISION, &name)
        || is_match(&REAL, title)
        || (kind == MainKind::Sonarr && is_match(&BEHIND_A_RESOLUTION, &name))
}

#[cfg(test)]
mod tests {
    use super::*;

    use MainKind::{Radarr, Sonarr};

    /// A name with `tail` behind the movie or episode, and what the *arr calls its quality.
    fn read(tail: &str, kind: MainKind) -> Parsed {
        let name = if kind == Radarr { "Movie.2020" } else { "Show.S01E05" };
        parse(&format!("{name}.{tail}"), kind)
    }

    /// What Radarr 5.0.3 to 7.1.2 and Sonarr 4.0.0 to 4.0.20 answered, all alike. Their `Unknown` is
    /// unknown here too: a newer version may know a marker they do not.
    #[test]
    fn every_supported_version_reads_these_qualities() {
        #[rustfmt::skip]
        let table = [
            // a source and a resolution
            ("1080p.BluRay.x264-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("2160p.UHD.BluRay.x265-GRP", "Bluray-2160p", "Bluray-2160p"),
            ("1080p.UHD.BluRay.x265-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("1080p.Blu-Ray.x264-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("576p.WEB-DL.x264-GRP", "WEBDL-480p", "WEBDL-480p"),
            ("1080p.WEB-DL.DD5.1.H.264-GRP", "WEBDL-1080p", "WEBDL-1080p"),
            ("2160p.AMZN.WEB-DL.H.265-GRP", "WEBDL-2160p", "WEBDL-2160p"),
            ("720p.WEBRip.x264-GRP", "WEBRip-720p", "WEBRip-720p"),
            ("1080p.WEB-Rip.x264-GRP", "WEBDL-1080p", "WEBDL-1080p"),
            ("AMZN.WEB-Rip.1080p-GRP", "WEBRip-1080p", "WEBRip-1080p"),
            ("1080p.WebHD.x265-GRP", "WEBDL-1080p", "WEBDL-1080p"),
            ("1080p.iTunesHD.x264-GRP", "WEBDL-1080p", "WEBDL-1080p"),
            ("720p.HDTV.x264-GRP", "HDTV-720p", "HDTV-720p"),
            ("2160p.HDTV.x265-GRP", "HDTV-2160p", "HDTV-2160p"),
            ("720p.BRRip.x264-GRP", "Bluray-720p", "Bluray-720p"),
            ("2160p.BDRip.HEVC-GRP", "Bluray-2160p", "Bluray-2160p"),
            ("1080p.BDLight.x265-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("1080p.DVDRip.x264-GRP", "DVD", "DVD"),
            ("720p.PDTV.x264-GRP", "HDTV-720p", "HDTV-720p"),
            ("1080p.SDTV-GRP", "HDTV-1080p", "HDTV-1080p"),
            // a source without a resolution
            ("BluRay.x264-GRP", "Bluray-720p", "Bluray-720p"),
            ("BD.x264.FLAC-GRP", "Bluray-720p", "Bluray-720p"),
            ("BDRip.x264-GRP", "Bluray-480p", "Bluray-480p"),
            ("BRRip-GRP", "Bluray-480p", "Bluray-480p"),
            ("WEB-DL.x264-GRP", "WEBDL-480p", "WEBDL-480p"),
            ("WEBRip.x264-GRP", "WEBRip-480p", "WEBRip-480p"),
            ("HDTV.x264-GRP", "SDTV", "SDTV"),
            ("WS.PDTV.XviD-GRP", "SDTV", "SDTV"),
            ("HR.WS.PDTV.XviD-GRP", "HDTV-720p", "HDTV-720p"),
            ("DVDRip.XviD-GRP", "DVD", "DVD"),
            ("UHD.BluRay-GRP", "Bluray-2160p", "Bluray-2160p"),
            ("UHD.WEB-DL.x265-GRP", "WEBDL-2160p", "WEBDL-2160p"),
            // a bare WEB
            ("1080p.WEB.h264-GRP", "WEBDL-1080p", "WEBDL-1080p"),
            ("1080p.WEB-GRP", "WEBDL-1080p", "WEBDL-1080p"),
            ("720p.WEB-GRP", "HDTV-720p", "WEBDL-720p"),
            ("720p.WEB.AAC-GRP", "HDTV-720p", "WEBDL-720p"),
            ("WEB.x264-GRP", "WEBDL-480p", "WEBDL-480p"),
            ("WEB-GRP", "Unknown", "Unknown"),
            ("1080p.x264.WEB", "WEBDL-1080p", "WEBDL-1080p"),
            ("1080p.x264.web", "HDTV-1080p", "HDTV-1080p"),
            // no source
            ("1080p.x264-GRP", "HDTV-1080p", "HDTV-1080p"),
            ("720p.HEVC-GRP", "HDTV-720p", "HDTV-720p"),
            ("480p.x264-GRP", "SDTV", "SDTV"),
            ("540p-GRP", "SDTV", "SDTV"),
            ("UHD.x265-GRP", "HDTV-2160p", "HDTV-2160p"),
            ("x264-GRP", "SDTV", "SDTV"),
            ("x265-GRP", "Unknown", "Unknown"),
            ("XviD-GRP", "Unknown", "Unknown"),
            ("1080p.mkv", "WEBDL-1080p", "HDTV-1080p"),
            ("1080p.x264.mp4", "HDTV-1080p", "HDTV-1080p"),
            ("x265.mkv", "WEBDL-720p", "HDTV-720p"),
            ("1080p.iso", "DVD", "Bluray-1080p"),
            ("x265.m2ts", "Bluray-720p", "Bluray-720p"),
            ("1920x1080.x264-GRP", "HDTV-1080p", "HDTV-1080p"),
            ("1440p.x265-GRP", "HDTV-1080p", "HDTV-1080p"),
            ("FHD.x265-GRP", "HDTV-1080p", "HDTV-1080p"),
            ("1080i.H264-GRP", "HDTV-1080p", "HDTV-1080p"),
            ("360p.x264-GRP", "SDTV", "SDTV"),
            ("HD-TV-GRP", "HDTV-720p", "HDTV-720p"),
            ("SD.TV-GRP", "SDTV", "SDTV"),
            // the last source and the first resolution count
            ("1080p.BluRay.WEB-DL.x264-GRP", "WEBDL-1080p", "WEBDL-1080p"),
            ("WEB-DL.1080p.BluRay.x264-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("BluRay.DVDRip-GRP", "DVD", "DVD"),
            ("DVDRip.WEB-DL-GRP", "WEBDL-480p", "WEBDL-480p"),
            ("720p.1080p.BluRay.x264-GRP", "Bluray-720p", "Bluray-720p"),
            ("1080p.4K.UHD.BluRay-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("4K.HEVC.1080p.BluRay-GRP", "Bluray-2160p", "Bluray-2160p"),
            // remuxes
            ("1080p.BluRay.REMUX.AVC-GRP", "Remux-1080p", "Bluray-1080p Remux"),
            ("2160p.UHD.BluRay.REMUX.HEVC-GRP", "Remux-2160p", "Bluray-2160p Remux"),
            ("BluRay.REMUX-GRP", "Remux-1080p", "Bluray-1080p Remux"),
            ("1080p.REMUX.AVC-GRP", "Remux-1080p", "Bluray-1080p Remux"),
            ("1080p-REMUX-GRP", "Remux-1080p", "Bluray-1080p Remux"),
            ("1080p.BluRay-REMUX-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("720p.BluRay.REMUX-GRP", "Bluray-720p", "Bluray-720p"),
            ("REMUX.AVC-GRP", "Unknown", "Unknown"),
            ("German.DL.1080p.BluRay.AVC-GRP", "Remux-1080p", "Bluray-1080p"),
            ("German.DL.2160p.UHD.BluRay.HEVC-GRP", "Remux-2160p", "Bluray-2160p"),
            ("1080p.WEB-DL.REMUX-GRP", "WEBDL-1080p", "WEBDL-1080p"),
            // disc images
            ("COMPLETE.UHD.BLURAY-GRP", "BR-DISK", "Bluray-2160p"),
            ("1080p.BluRay.AVC.DTS-HD.MA-GRP", "BR-DISK", "Bluray-1080p"),
            ("1080p.BluRay.AVC.x264-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("1080p.BluRay.HEVC-GRP", "Bluray-1080p", "Bluray-1080p"),
            ("2160p.UHD.BluRay.HEVC-GRP", "BR-DISK", "Bluray-2160p"),
            ("2160p.BluRay.HEVC.x265-GRP", "Bluray-2160p", "Bluray-2160p"),
            ("BR-DISK-GRP", "BR-DISK", "Unknown"),
            ("1080p.BluRay.VC-1-GRP", "BR-DISK", "Bluray-1080p"),
            ("BD50.1080p-GRP", "BR-DISK", "HDTV-1080p"),
            ("3D.BD.1080p-GRP", "BR-DISK", "Bluray-1080p"),
            ("Disc.1.BluRay-GRP", "BR-DISK", "Bluray-720p"),
            // XviD on a Blu-ray
            ("1080p.BluRay.XviD-GRP", "Bluray-480p", "Bluray-480p"),
            ("720p.BluRay.DivX-GRP", "Bluray-480p", "Bluray-480p"),
            ("1080p.BDRip.XviD-GRP", "Bluray-1080p", "Bluray-1080p"),
            // cams, screeners and the like
            ("HDCAM.x264-GRP", "CAM", "SDTV"),
            ("1080p.CAM.x264-GRP", "CAM", "HDTV-1080p"),
            ("1080p.TS.x264-GRP", "TELESYNC", "HDTV-1080p"),
            ("TS.XviD-GRP", "TELESYNC", "Unknown"),
            ("HDTS.x264-GRP", "TELESYNC", "SDTV"),
            ("HDTC.x264-GRP", "TELECINE", "SDTV"),
            ("DVDSCR.XviD-GRP", "DVDSCR", "Unknown"),
            ("SCREENER.XviD-GRP", "DVDSCR", "Unknown"),
            ("WORKPRINT.XviD-GRP", "WORKPRINT", "Unknown"),
            ("R5.LiNE.XviD-GRP", "REGIONAL", "Unknown"),
            ("DVD-R-GRP", "DVD-R", "DVD"),
            ("PAL.DVD9-GRP", "DVD-R", "DVD"),
            ("DVD-Rip.XviD-GRP", "Unknown", "DVD"),
            ("Raw-HD-GRP", "Raw-HD", "Raw-HD"),
            ("1080i.HDTV.MPEG2-GRP", "Raw-HD", "Raw-HD"),
            ("1080i.HDTV.mpeg2-GRP", "HDTV-1080p", "HDTV-1080p"),
            // no source to them
            ("HDTVRip.x264-GRP", "SDTV", "SDTV"),
            ("720p.HDTVRip-GRP", "HDTV-720p", "HDTV-720p"),
            ("1080p.HDRip.x264-GRP", "HDTV-1080p", "HDTV-1080p"),
            ("HDLight.1080p.x264-GRP", "HDTV-1080p", "HDTV-1080p"),
            ("1080p.DSRip.x264-GRP", "HDTV-1080p", "HDTV-1080p"),
            // anime
            ("(BD.1080p.x265)", "Bluray-1080p", "Bluray-1080p"),
            ("(BD)", "Bluray-720p", "Bluray-720p"),
            ("[WEBDL]", "WEBDL-720p", "WEBDL-720p"),
            ("[HDTV]", "HDTV-720p", "HDTV-720p"),
            ("[WEB.1080p]", "WEBDL-1080p", "WEBDL-1080p"),
            ("(1080p.BD)", "Bluray-1080p", "Bluray-1080p"),
            ("[BD1080p]", "Bluray-1080p", "Bluray-1080p"),
            ("(DVD.480p)", "DVD", "DVD"),
        ];
        for (tail, radarr, sonarr) in table {
            for (kind, theirs) in [(Radarr, radarr), (Sonarr, sonarr)] {
                let got = read(tail, kind);
                let theirs = Some(theirs).filter(|q| *q != "Unknown");
                assert_eq!(got.quality.map(|q| q.name(kind)), theirs, "{tail} ({kind:?})");
                assert_eq!(got.unparsed, theirs.is_none().then_some(Unparsed::Nothing), "{tail} ({kind:?})");
            }
        }
    }

    #[test]
    fn what_the_versions_read_differently_is_unknown() {
        for (tail, radarr, sonarr) in [
            ("WEB.HEVC-GRP", true, true),                  // WEB-DL since Radarr 5.14 and Sonarr 4.0.9
            ("720p.REMUX-GRP", true, true),                // a Blu-ray since 5.14 and 4.0.5, unknown before
            ("1080p.Hybrid.WEB-GRP", true, false),         // WEB-DL since Radarr 5.28, HDTV before and in Sonarr
            ("UHDBDRip.x265-GRP", true, false),            // a Blu-ray since Radarr 5.28
            ("[4K].x265-GRP", true, false),                // 2160p since Radarr 5.28
            ("WEB.H266-GRP", true, false),                 // WEB-DL since Radarr 7.1
            ("576p.BluRay-GRP", false, true),              // Bluray-576p since Sonarr 4.0.15, 480p before
            ("480i.DVDRip.x264-GRP", false, false),        // the resolution does not matter to a DVD
            ("1080p.WEB.HEVC-GRP", false, false),          // the resolution makes it a WEB-DL everywhere
            ("1080p.BluRay.Hybrid-REMUX-GRP", true, true), // a remux since 5.14 and 4.0.15
        ] {
            for (kind, differ) in [(Radarr, radarr), (Sonarr, sonarr)] {
                let unparsed = read(tail, kind).unparsed;
                assert_eq!(unparsed == Some(Unparsed::VersionsDiffer), differ, "{tail} ({kind:?}): {unparsed:?}");
            }
        }
    }

    /// An up-to-date *arr reads by the newest patterns alone.
    #[test]
    fn only_the_versions_from_the_instances_on_count() {
        let read = |title: &str, kind, version: &str| {
            let parsed = parse_since(title, kind, crate::filter::version(version));
            parsed.quality.map(|q| q.name(kind)).ok_or(parsed.unparsed.unwrap_or(Unparsed::Nothing))
        };
        let differ = Err(Unparsed::VersionsDiffer);
        for (title, kind, version, quality) in [
            ("Show.S01E05.576p.BluRay.x264-GRP", Sonarr, "4.0.9.2244", differ),
            ("Show.S01E05.576p.BluRay.x264-GRP", Sonarr, "4.0.15.2940", differ),
            ("Show.S01E05.576p.BluRay.x264-GRP", Sonarr, "4.0.15.2941", Ok("Bluray-576p")),
            ("Show.S01E05.WEB.HEVC-GRP", Sonarr, "4.0.5.1710", differ),
            ("Show.S01E05.WEB.HEVC-GRP", Sonarr, "4.0.9.2244", Ok("WEBDL-480p")),
            ("Movie.2020.UHDBDRip.x265-GRP", Radarr, "5.14.0.9383", differ),
            ("Movie.2020.UHDBDRip.x265-GRP", Radarr, "7.0.3.10918", Ok("Bluray-480p")),
            ("Movie.2020.WEB.H266-GRP", Radarr, "7.0.3.10918", differ),
            ("Movie.2020.WEB.H266-GRP", Radarr, "9.0.0.1", Ok("WEBDL-480p")),
            // Not a version: any may be meant.
            ("Movie.2020.WEB.H266-GRP", Radarr, "7", differ),
        ] {
            assert_eq!(read(title, kind, version), quality, "{title} in {version}");
        }
    }

    /// Without one of the words of [`CHANGED`] only the newest generation is asked. A word missing
    /// there would hide that the versions differ.
    #[test]
    fn the_generations_differ_only_by_the_words_they_are_known_to() {
        let words = [
            "1080p",
            "720p",
            "576p",
            "480i",
            "UHD",
            "4K",
            "WEB",
            "WEB-DL",
            "WEBRip",
            "BluRay",
            "BDRip",
            "BD",
            "HDTV",
            "PDTV",
            "DVDRip",
            "HD-DVDRip",
            "Hybrid",
            "REMUX",
            "Hybrid-REMUX",
            "HEVC",
            "AVC",
            "x264",
            "H.266",
            "XviD",
            "German.DL",
            "COMPLETE",
            "TELESYNCH",
            "TS",
            "NEWCAM",
            "R5",
            "SCR",
            "MPEG2",
            "[4K]",
            "PROPER",
        ];
        let mut asked = 0;
        for a in words {
            for b in words {
                for c in ["", ".x265", ".BluRay", ".1080p"] {
                    for kind in [Radarr, Sonarr] {
                        let title = format!("Name.2020.{a}.{b}{c}-GRP");
                        let lower = title.to_lowercase();
                        if CHANGED.iter().any(|w| lower.contains(w)) {
                            continue;
                        }
                        let all: Vec<_> = (0..GENERATIONS).map(|g| by_name(&title, &title, &lower, kind, g)).collect();
                        assert!(all.iter().all(|q| *q == all[0]), "{title} ({kind:?}): {all:?}");
                        asked += 1;
                    }
                }
            }
        }
        assert!(asked > 1000, "{asked}");
    }

    #[test]
    fn a_telesync_keeps_its_resolution_and_a_cam_does_not() {
        let q = |tail| read(tail, Radarr).quality.map(|q| (q.name(Radarr), q.resolution));
        assert_eq!(q("1080p.TS.x264-GRP"), Some(("TELESYNC", 1080)));
        assert_eq!(q("TS.x264-GRP"), Some(("TELESYNC", 0)));
        assert_eq!(q("1080p.HDCAM.x264-GRP"), Some(("CAM", 0)));
        assert_eq!(q("1080p.DVDRip.x264-GRP"), Some(("DVD", 0)));
        assert_eq!(read("DVDRip.x264-GRP", Sonarr).quality.map(|q| q.resolution), Some(480));
    }

    /// Both *arr turn `_` into a space before they read a quality (spec §13 P15).
    #[test]
    fn underscores_separate_words_as_spaces_do() {
        for (title, quality) in [
            ("Frieren_-_05_1080p_WEB-DL_AAC2.0_H.264-GRP", "WEBDL-1080p"),
            ("Frieren_-_05_720p_HDTV_x264-GRP", "HDTV-720p"),
            ("Frieren_-_05_2160p_WEB_H265-GRP", "WEBDL-2160p"),
            ("Frieren__2025__-_05_1080p___WEBDL_H264_AAC__GRP", "WEBDL-1080p"),
        ] {
            for kind in [Radarr, Sonarr] {
                assert_eq!(parse(title, kind).quality.map(|q| q.name(kind)), Some(quality), "{title} ({kind:?})");
            }
        }
        // Radarr's `Blu_Ray` is a Blu-ray, Sonarr's none.
        assert_eq!(read("1080p.Blu_Ray.x264-GRP", Radarr).quality.map(|q| q.name(Radarr)), Some("Bluray-1080p"));
        assert_eq!(read("1080p.Blu_Ray.x264-GRP", Sonarr).quality.map(|q| q.name(Sonarr)), Some("HDTV-1080p"));
    }

    #[test]
    fn some_titles_are_not_read_at_all() {
        for (title, why) in [
            ("a".repeat(MAX_TITLE + 1).as_str(), Unparsed::TooLong),
            ("Movie.2020.1080p.BluRay.x264\n-GRP", Unparsed::ControlCharacter),
            ("Movie.2020.1080p.Blu\u{200d}Ray.x264-GRP", Unparsed::OddCharacter),
            ("Movie.2020.1080p.TELE\u{17f}YNC.x264-GRP", Unparsed::OddCharacter),
            ("Movie.2020.REPAC\u{212a}.1080p.BluRay.x264-GRP", Unparsed::OddCharacter), // the Kelvin sign
            ("Movie.2020.\u{661}080p.BluRay.x264-GRP", Unparsed::OddCharacter),
            ("PRG-462x.yaRulB.p0801.0202.eivoM", Unparsed::Reversed),
        ] {
            for kind in [Radarr, Sonarr] {
                assert_eq!(parse(title, kind), Parsed { unparsed: Some(why), ..Parsed::default() }, "{title}");
            }
        }
        // Letters and marks of other languages are nothing odd.
        for title in [
            "Amélie.2001.REPACK.1080p.BluRay.x264-ГРП",
            "僕のヒーロー.2020.1080p.BluRay.x264-GRP",
            "L’Été.2020.1080p.BluRay.–.GRP",
        ] {
            assert_eq!(parse(title, Radarr).quality.map(|q| q.name(Radarr)), Some("Bluray-1080p"), "{title}");
        }
    }

    #[test]
    fn revisions() {
        for (title, revised) in [
            ("Movie.2020.PROPER.1080p.BluRay.x264-GRP", true),
            ("Movie.2020.REPACK2.720p.WEB-DL.x264-GRP", true),
            ("Movie.2020.RERIP.720p.WEB-DL.x264-GRP", true),
            ("Movie.2020.REAL.1080p.BluRay.x264-GRP", true),
            ("The.Real.Movie.2020.1080p.BluRay.x264-GRP", false),
            ("Show.S01E01.1080p.WEB-DL.x264.v2-GRP", true),
            ("Show.S01E01v3.1080p.WEB-DL.x264-GRP", true),
            ("[Group] Show - 05 [v2][1080p]", true),
            ("Movie.2020.1080p.BluRay.x264-GRP", false),
            ("Movie.2020.1080p.WEB-DL.x264.v1-GRP", false),
        ] {
            assert_eq!(parse(title, Sonarr).revised, revised, "{title}");
        }
        // Behind a resolution at the very end only Sonarr reads it.
        assert!(parse("Show - 05 1080p v2", Sonarr).revised);
        assert!(!parse("Show - 05 1080p v2", Radarr).revised);
    }

    #[test]
    fn enum_values_follow_the_probe() {
        let of = |tail, kind| read(tail, kind).quality.map(|q| (q.source_value(kind), q.modifier_value())).unwrap();
        assert_eq!(of("1080p.BluRay.REMUX-GRP", Radarr), (9, 5));
        assert_eq!(of("COMPLETE.BLURAY-GRP", Radarr), (9, 4));
        assert_eq!(of("Raw-HD-GRP", Radarr), (6, 3));
        assert_eq!(of("DVDSCR-GRP", Radarr), (5, 2));
        assert_eq!(of("R5-GRP", Radarr), (5, 1));
        assert_eq!(of("DVD-R-GRP", Radarr), (5, 5));
        assert_eq!(of("720p.WEB-DL-GRP", Radarr), (7, 0));
        assert_eq!(of("1080p.BluRay.REMUX-GRP", Sonarr).0, 7);
        assert_eq!(of("Raw-HD-GRP", Sonarr).0, 2);
        assert_eq!(of("720p.WEB-DL-GRP", Sonarr).0, 3);
    }
}
