//! What a release name says about the release: resolution, source, codec, group and so on
//! (docs/specs/indexer-proxy.md §8.7, "Reading a title"). For browsing the manual search only; it is
//! not the *arr's quality parser and never decides a download. Pure and bounded.
//!
//! The title is cut into words (letters, digits and `+`; everything else separates). Each field has a
//! small scanner over the words that marks the ones it used; the year, the group, the languages and the
//! flags then use those marks to tell a release marker from a word of the movie's own title (the
//! `Italian` in `The.Italian.Job.2003.1080p` is not a language, the `Italian` in
//! `Title.2003.ITALIAN.1080p` is).
//!
//! The group and the languages are read as the *arr read them, by the release filter's port of their
//! parsers (`crate::filter`); the tables here add what the *arr do not tell (`multi`, `vostfr`) and
//! stand in where the port is not sure.

use serde::Serialize;
use utoipa::ToSchema;

use crate::arr::MainKind;
use crate::filter::{language, title as arr_title};

/// Titles longer than this (bytes) are not read.
pub const MAX_TITLE: usize = 1024;
/// Words looked at; a title with more is read up to here.
const MAX_WORDS: usize = 256;

/// What was read from one title; every field is `None`/empty when the title does not say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct ParsedRelease {
    /// Lines of vertical resolution: 480, 576, 720, 1080 or 2160.
    pub resolution: Option<u32>,
    /// `bluray`, `remux`, `web-dl`, `webrip`, `hdtv`, `dvd`, `cam`, `telesync`, `vhs` …
    pub source: Option<String>,
    /// `h264`, `h265`, `av1`, `xvid`, `mpeg2`, `vc1`.
    pub codec: Option<String>,
    /// The best audio named: `atmos`, `truehd`, `dts-hd`, `dts`, `ddp`, `ac3`, `aac`, `flac`, `opus`, `mp3`.
    pub audio: Option<String>,
    /// `dv`, `hdr10+`, `hdr10`, `hdr`, `hlg`.
    pub hdr: Option<String>,
    /// The release group (after the last dash).
    pub group: Option<String>,
    pub year: Option<i32>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// A whole season (`S01` without an episode).
    pub season_pack: bool,
    /// Lower-case language words found: `german`, `french`, `multi`, `vostfr` …
    pub languages: Vec<String>,
    /// `proper`, `repack`, `internal`, `3d`, `sample`, `extended` …
    pub flags: Vec<String>,
}

/// One word of the title.
struct Word<'a> {
    text: &'a str,
    start: usize,
    end: usize,
    /// The character right before it and right after it (`'\0'` at the ends).
    before: char,
    after: char,
}

impl Word<'_> {
    fn is(&self, s: &str) -> bool {
        self.text.eq_ignore_ascii_case(s)
    }

    fn starts(&self, prefix: &str) -> bool {
        self.text.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
    }

    /// The text after `prefix` when the word starts with it.
    fn after_prefix(&self, prefix: &str) -> Option<&str> {
        if self.starts(prefix) { self.text.get(prefix.len()..) } else { None }
    }

    fn contains(&self, needle: &str) -> bool {
        self.text.to_ascii_lowercase().contains(needle)
    }
}

fn words(title: &str) -> Vec<Word<'_>> {
    fn close<'a>(title: &'a str, out: &mut Vec<Word<'a>>, s: usize, e: usize) {
        let before = title.get(..s).and_then(|h| h.chars().next_back()).unwrap_or('\0');
        let after = title.get(e..).and_then(|t| t.chars().next()).unwrap_or('\0');
        if let Some(text) = title.get(s..e) {
            out.push(Word { text, start: s, end: e, before, after });
        }
    }
    let mut out: Vec<Word<'_>> = Vec::with_capacity(24);
    let mut start: Option<usize> = None;
    for (i, c) in title.char_indices() {
        if out.len() >= MAX_WORDS {
            return out;
        }
        if c.is_alphanumeric() || c == '+' {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            close(title, &mut out, s, i);
        }
    }
    if let Some(s) = start {
        close(title, &mut out, s, title.len());
    }
    out
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A number of at most `max_len` digits.
fn number(s: &str, max_len: usize) -> Option<u32> {
    if s.len() > max_len || !all_digits(s) { None } else { s.parse().ok() }
}

fn lookup(table: &[(&'static str, &'static str)], w: &Word<'_>) -> Option<&'static str> {
    table.iter().find(|(k, _)| w.is(k)).map(|(_, v)| *v)
}

const RESOLUTIONS: [u32; 5] = [480, 576, 720, 1080, 2160];

/// `1080p`, `1080i`, `720p50`, `1920x1080`.
fn resolution_of(w: &Word<'_>) -> Option<u32> {
    let t = w.text;
    if let Some((a, b)) = t.split_once(['x', 'X']) {
        let h = number(b, 4)?;
        return (number(a, 4).is_some_and(|w| w >= 320) && RESOLUTIONS.contains(&h)).then_some(h);
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if !(3..=4).contains(&digits) {
        return None;
    }
    let (num, rest) = t.split_at(digits);
    let mut rest = rest.chars();
    if !matches!(rest.next(), Some('p' | 'P' | 'i' | 'I')) {
        return None;
    }
    // `1080p60`: a frame rate may follow.
    if !rest.as_str().is_empty() && !all_digits(rest.as_str()) {
        return None;
    }
    let n = number(num, 4)?;
    RESOLUTIONS.contains(&n).then_some(n)
}

// ---- source -------------------------------------------------------------------------------

/// Ranks of the sources: the better one wins when a title names several.
fn source_rank(s: &str) -> u8 {
    match s {
        "remux" => 8,
        "bluray" => 7,
        "web-dl" => 6,
        "webrip" => 5,
        "hdtv" => 4,
        "dvd" => 3,
        "telesync" => 2,
        "cam" => 1,
        _ => 0, // vhs
    }
}

fn source_of(ws: &[Word<'_>], i: usize) -> Option<&'static str> {
    let w = ws.get(i)?;
    let next = ws.get(i.saturating_add(1));
    let nx = |s: &str| next.is_some_and(|n| n.is(s));
    if w.contains("remux") {
        return Some("remux");
    }
    if w.contains("bluray") || w.contains("blueray") || w.is("bdrip") || w.is("brrip") || w.is("bd") {
        return Some("bluray");
    }
    if w.is("bdmv") || w.is("bdiso") || w.is("bd25") || w.is("bd50") || w.is("bd66") || w.is("bd100") {
        return Some("bluray");
    }
    if w.is("blu") && nx("ray") {
        return Some("bluray");
    }
    if w.starts("webdl") {
        return Some("web-dl");
    }
    if w.starts("webrip") || w.is("webhdrip") {
        return Some("webrip");
    }
    if w.is("web") {
        // `WEB-DL` and a bare `WEB` are web downloads (as the *arr reads them); `WEB-Rip` is a rip.
        return Some(if nx("rip") { "webrip" } else { "web-dl" });
    }
    if w.is("hdtv") || w.is("pdtv") || w.is("sdtv") || w.is("dsr") || w.is("dsrip") || w.is("tvrip") || w.is("hdtvrip")
    {
        return Some("hdtv");
    }
    if w.starts("dvd") {
        return Some("dvd");
    }
    let inner_ts = w.is("ts") && i > 0 && i.saturating_add(1) < ws.len();
    if w.is("telesync") || w.is("hdts") || w.is("tsrip") || inner_ts {
        return Some("telesync");
    }
    if w.is("cam") || w.is("camrip") || w.is("hdcam") {
        return Some("cam");
    }
    if w.is("vhs") || w.is("vhsrip") {
        return Some("vhs");
    }
    None
}

// ---- codec, audio, hdr ----------------------------------------------------------------------

fn codec_of(ws: &[Word<'_>], i: usize) -> Option<&'static str> {
    let w = ws.get(i)?;
    let next = ws.get(i.saturating_add(1)).map(|n| n.text);
    let pair = |a: &str, b: &str| w.is(a) && next == Some(b);
    if w.is("x264") || w.is("h264") || w.is("avc") || w.is("avc1") || pair("h", "264") || pair("x", "264") {
        return Some("h264");
    }
    if w.is("x265") || w.is("h265") || w.is("hevc") || pair("h", "265") || pair("x", "265") {
        return Some("h265");
    }
    if w.is("av1") {
        return Some("av1");
    }
    if w.is("xvid") || w.is("divx") || w.is("dvix") {
        return Some("xvid");
    }
    if w.is("mpeg2") || pair("mpeg", "2") {
        return Some("mpeg2");
    }
    if w.is("vc1") || pair("vc", "1") {
        return Some("vc1");
    }
    None
}

/// Audio names in the order of the contract: the first listed that a title names wins.
const AUDIO_ORDER: [&str; 10] = ["atmos", "truehd", "dts-hd", "dts", "ddp", "ac3", "aac", "flac", "opus", "mp3"];

fn audio_of(ws: &[Word<'_>], i: usize) -> Option<&'static str> {
    let w = ws.get(i)?;
    let next = ws.get(i.saturating_add(1));
    let nx = |s: &str| next.is_some_and(|n| n.is(s));
    // `DDP5`, `DDP`, `DD+`, `DD+5`: the channel digits may be stuck to the name.
    let digits_after = |p: &str| w.after_prefix(p).is_some_and(|r| r.is_empty() || all_digits(r));
    if w.is("atmos") {
        return Some("atmos");
    }
    if w.is("truehd") || (w.is("true") && nx("hd")) {
        return Some("truehd");
    }
    if w.is("dtshd") || w.is("dtshdma") || w.is("dtsma") || w.is("dtsx") {
        return Some("dts-hd");
    }
    if w.is("dts") {
        return Some(if nx("hd") || nx("hdma") || nx("ma") || nx("x") { "dts-hd" } else { "dts" });
    }
    if digits_after("ddp") || w.is("ddplus") || w.is("eac3") || w.after_prefix("dd+").is_some() {
        return Some("ddp");
    }
    if w.is("ac3") || digits_after("dd") {
        return Some("ac3");
    }
    if w.after_prefix("aac").is_some_and(|r| r.is_empty() || all_digits(r) || r.eq_ignore_ascii_case("lc")) {
        return Some("aac");
    }
    if digits_after("flac") {
        return Some("flac");
    }
    if w.is("opus") {
        return Some("opus");
    }
    if w.is("mp3") {
        return Some("mp3");
    }
    None
}

const HDR_ORDER: [&str; 5] = ["dv", "hdr10+", "hdr10", "hdr", "hlg"];

fn hdr_of(ws: &[Word<'_>], i: usize) -> Option<&'static str> {
    let w = ws.get(i)?;
    let next = ws.get(i.saturating_add(1));
    let nx = |s: &str| next.is_some_and(|n| n.is(s));
    if w.is("dovi") || w.is("dolbyvision") || (w.is("dolby") && nx("vision")) || (w.is("dv") && i > 0) {
        return Some("dv");
    }
    if w.is("hdr10+") || w.is("hdr10plus") || (w.is("hdr10") && nx("plus")) {
        return Some("hdr10+");
    }
    if w.is("hdr10") {
        return Some("hdr10");
    }
    if w.is("hdr") {
        return Some("hdr");
    }
    if w.is("hlg") {
        return Some("hlg");
    }
    None
}

// ---- season and episode -----------------------------------------------------------------------

/// `S01`, `S01E02`, `S01E02E03`: the season and the first episode.
fn sxxeyy(w: &Word<'_>) -> Option<(u32, Option<u32>)> {
    let rest = w.after_prefix("s")?;
    let d = rest.bytes().take_while(u8::is_ascii_digit).count();
    let season = number(rest.get(..d)?, 3)?;
    let mut tail = rest.get(d..)?;
    let mut first = None;
    while let Some(after_e) = tail.strip_prefix(['e', 'E']) {
        let n = after_e.bytes().take_while(u8::is_ascii_digit).count();
        let ep = number(after_e.get(..n)?, 4)?;
        first.get_or_insert(ep);
        tail = after_e.get(n..)?;
    }
    tail.is_empty().then_some((season, first))
}

/// `1x02`.
fn nxnn(w: &Word<'_>) -> Option<(u32, u32)> {
    let (a, b) = w.text.split_once(['x', 'X'])?;
    if a.len() > 2 || !(2..=3).contains(&b.len()) {
        return None;
    }
    Some((number(a, 2)?, number(b, 3)?))
}

#[derive(Default)]
struct Found {
    resolution: Option<u32>,
    source: Option<&'static str>,
    codec: Option<&'static str>,
    audio: Option<&'static str>,
    hdr: Option<&'static str>,
    season: Option<u32>,
    episode: Option<u32>,
}

const EXTENSIONS: [&str; 15] =
    ["mkv", "avi", "mp4", "m4v", "mov", "wmv", "m2ts", "iso", "nzb", "rar", "par2", "zip", "torrent", "srt", "nfo"];

fn is_extension(w: &Word<'_>) -> bool {
    EXTENSIONS.iter().any(|e| w.is(e))
}

// ---- languages and flags ------------------------------------------------------------------------

/// Words that name a language, with the name they are reported under.
const LANGUAGES: &[(&str, &str)] = &[
    ("german", "german"),
    ("deutsch", "german"),
    ("french", "french"),
    ("francais", "french"),
    ("truefrench", "truefrench"),
    ("vff", "vff"),
    ("vfq", "vfq"),
    ("vfi", "vfi"),
    ("vostfr", "vostfr"),
    ("multi", "multi"),
    ("dual", "dual"),
    ("nordic", "nordic"),
    ("italian", "italian"),
    ("ita", "italian"),
    ("spanish", "spanish"),
    ("latino", "latino"),
    ("castellano", "castellano"),
    ("dutch", "dutch"),
    ("swedish", "swedish"),
    ("danish", "danish"),
    ("norwegian", "norwegian"),
    ("finnish", "finnish"),
    ("polish", "polish"),
    ("russian", "russian"),
    ("rus", "russian"),
    ("japanese", "japanese"),
    ("jpn", "japanese"),
    ("korean", "korean"),
    ("kor", "korean"),
    ("chinese", "chinese"),
    ("hindi", "hindi"),
    ("turkish", "turkish"),
    ("portuguese", "portuguese"),
    ("brazilian", "brazilian"),
    ("english", "english"),
];

/// Language words that are not also ordinary words of a title.
const SAFE_LANGUAGES: [&str; 7] = ["multi", "truefrench", "vff", "vfq", "vostfr", "dual", "nordic"];

const FLAGS: &[(&str, &str)] = &[
    ("proper", "proper"),
    ("repack", "repack"),
    ("rerip", "rerip"),
    ("internal", "internal"),
    ("3d", "3d"),
    ("sample", "sample"),
    ("extended", "extended"),
    ("unrated", "unrated"),
    ("remastered", "remastered"),
    ("limited", "limited"),
    ("readnfo", "readnfo"),
    ("hybrid", "hybrid"),
    ("uncut", "uncut"),
    ("theatrical", "theatrical"),
    ("imax", "imax"),
    ("dc", "directors-cut"),
];

/// Flags that are safe to read where no release marker was found.
const SAFE_FLAGS: [&str; 4] = ["repack", "rerip", "readnfo", "internal"];

/// Whether a word is one the tables above or the scanners know (so it cannot be a group name).
fn known_word(w: &Word<'_>) -> bool {
    let ws = std::slice::from_ref(w);
    resolution_of(w).is_some()
        || source_of(ws, 0).is_some()
        || codec_of(ws, 0).is_some()
        || audio_of(ws, 0).is_some()
        || hdr_of(ws, 0).is_some()
        || lookup(LANGUAGES, w).is_some()
        || lookup(FLAGS, w).is_some()
        || is_extension(w)
        || ["dl", "hd", "ma", "hdma", "rip", "uhd", "4k", "web"].iter().any(|k| w.is(k))
}

/// The title without a trailing extension, trailing `[tags]` and what a poster adds (`-xpost`).
fn without_tail(title: &str) -> &str {
    let mut rest = title.trim_end();
    for _ in 0..4 {
        let before = rest;
        if let Some(dot) = rest.rfind('.')
            && rest.get(dot.saturating_add(1)..).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        {
            rest = rest.get(..dot).unwrap_or(rest).trim_end();
        }
        if rest.ends_with(']')
            && let Some(open) = rest.rfind('[')
            && open > 0
        {
            rest = rest.get(..open).unwrap_or(rest).trim_end();
        }
        rest = crate::filter::title::without_poster_word(rest).trim_end();
        if rest == before {
            break;
        }
    }
    rest
}

/// The group the *arr read: "" for none, `None` where that is not sure. Where their versions differ
/// it is over a language at the end (`-GRP-GER`), which only the newer ones know for one.
fn arr_group(title: &str, kind: MainKind) -> Option<String> {
    let mut read = arr_title::groups(title, kind)?;
    if read.len() > 1 {
        read.retain(|g| !language::names_one(kind, g));
    }
    if read.len() == 1 { read.pop() } else { None }
}

/// The group as the *arr reads it, or by its place in the name where that is not sure.
fn group_of(title: &str, ws: &[Word<'_>], marked: &[bool], kind: MainKind) -> Option<String> {
    // A name without a release marker is a bare title: its last word is no group.
    if marked.contains(&true)
        && let Some(read) = arr_group(title, kind)
    {
        // The *arr also take the rest of a tag for a part of the group (`Raw-HD-GRP`, `VC-1-GRP`), and
        // `[1080p]` at the end for a group. Neither says who made the release.
        let tag = |s: &str| all_digits(s) || words(s).iter().all(known_word);
        let mut group = read.trim();
        while let Some((_, rest)) = group.split_once('-').filter(|(front, _)| tag(front)) {
            group = rest;
        }
        return (!group.is_empty() && !tag(group)).then(|| group.to_owned());
    }
    group_by_place(title, ws, marked)
}

fn group_by_place(title: &str, ws: &[Word<'_>], marked: &[bool]) -> Option<String> {
    let rest = without_tail(title);
    if let Some(dash) = rest.rfind('-') {
        let cand = rest.get(dash.saturating_add(1)..).unwrap_or("");
        let n = cand.chars().count();
        let plausible = (2..=20).contains(&n)
            && cand.chars().all(|c| c.is_alphanumeric() || c == '_')
            && !all_digits(cand)
            && !ws.iter().any(|w| w.start > dash && w.is(cand) && known_word(w));
        // Something that reads as a release marker must come before the dash: `Spider-Man` is a title.
        let after_marker = ws.iter().zip(marked).any(|(w, m)| *m && w.end <= dash);
        if plausible && after_marker {
            return Some(cand.to_owned());
        }
    }
    // Fansub style: `[Group] Title - 05 [1080p]`.
    let inner = title.strip_prefix('[')?;
    let close = inner.find(']')?;
    let name = inner.get(..close)?.trim();
    let n = name.chars().count();
    let tail = inner.get(close.saturating_add(1)..)?.trim();
    let first = ws.first()?;
    ((2..=32).contains(&n) && !tail.is_empty() && !all_digits(name) && !known_word(first)).then(|| name.to_owned())
}

/// The languages the *arr reads in the release's part of the name, under the names used here.
/// `text` starts at the first release marker, so a word of the title is no language, and `group` is
/// not one either (`-ES`).
fn arr_languages(text: &str, group: Option<&str>, kind: MainKind) -> Vec<String> {
    let without = group.and_then(|g| text.rsplit_once(g)).map(|(front, rest)| format!("{front}{rest}"));
    let read = language::parse(kind, without.as_deref().unwrap_or(text));
    let names = read.into_iter().filter(|l| ![language::UNKNOWN, language::ORIGINAL].contains(l));
    names
        .map(|l| match l {
            "Spanish (Latino)" => "latino".to_owned(),
            "Portuguese (Brazil)" => "brazilian".to_owned(),
            l => l.to_lowercase(),
        })
        .collect()
}

/// Reads a release title.
pub fn parse(title: &str) -> ParsedRelease {
    let mut out = ParsedRelease::default();
    if title.len() > MAX_TITLE || title.trim().is_empty() {
        return out;
    }
    let ws = words(title);
    let mut marked = vec![false; ws.len()];
    let mut f = Found::default();
    let set = |marked: &mut Vec<bool>, i: usize, n: usize| {
        for k in i..i.saturating_add(n) {
            if let Some(m) = marked.get_mut(k) {
                *m = true;
            }
        }
    };

    let mut uhd = false;
    for (i, w) in ws.iter().enumerate() {
        if let Some(r) = resolution_of(w) {
            f.resolution.get_or_insert(r);
            set(&mut marked, i, 1);
        } else if w.is("4k") || w.is("uhd") {
            uhd = true;
            set(&mut marked, i, 1);
        }
        if let Some(s) = source_of(&ws, i) {
            if f.source.is_none_or(|old| source_rank(s) > source_rank(old)) {
                f.source = Some(s);
            }
            set(&mut marked, i, 1);
        }
        if let Some(c) = codec_of(&ws, i) {
            f.codec.get_or_insert(c);
            set(&mut marked, i, 1);
        }
        if let Some(a) = audio_of(&ws, i) {
            let pos = |x: &str| AUDIO_ORDER.iter().position(|y| *y == x);
            if f.audio.is_none_or(|old| pos(a) < pos(old)) {
                f.audio = Some(a);
            }
            set(&mut marked, i, 1);
        }
        if let Some(h) = hdr_of(&ws, i) {
            let pos = |x: &str| HDR_ORDER.iter().position(|y| *y == x);
            if f.hdr.is_none_or(|old| pos(h) < pos(old)) {
                f.hdr = Some(h);
            }
            set(&mut marked, i, 1);
        }
    }
    if f.resolution.is_none() && uhd {
        f.resolution = Some(2160);
    }

    // Season and episode.
    for (i, w) in ws.iter().enumerate() {
        let next = ws.get(i.saturating_add(1));
        if let Some((s, e)) = sxxeyy(w) {
            f.season.get_or_insert(s);
            let separate = next.and_then(|n| n.after_prefix("e")).filter(|d| all_digits(d)).and_then(|d| number(d, 4));
            if let Some(e) = e.or(separate) {
                f.episode.get_or_insert(e);
            }
            set(&mut marked, i, 1);
        } else if let Some((s, e)) = nxnn(w) {
            f.season.get_or_insert(s);
            f.episode.get_or_insert(e);
            set(&mut marked, i, 1);
        } else if (w.is("season") || w.is("seasons")) && next.is_some_and(|n| number(n.text, 3).is_some()) {
            f.season.get_or_insert(next.and_then(|n| number(n.text, 3)).unwrap_or(0));
            set(&mut marked, i, 2);
        } else if (w.is("episode") || w.is("ep")) && next.is_some_and(|n| number(n.text, 4).is_some()) {
            f.episode.get_or_insert(next.and_then(|n| number(n.text, 4)).unwrap_or(0));
            set(&mut marked, i, 2);
        }
    }
    // Fansub numbering: `[Group] Title - 05 [1080p]`.
    if f.season.is_none() && f.episode.is_none() && title.starts_with('[') {
        for (i, w) in ws.iter().enumerate() {
            let spaced = title.get(..w.start).is_some_and(|h| h.ends_with(" - "));
            if spaced && number(w.text, 4).is_some_and(|n| n > 0) && matches!(w.after, ' ' | '[' | '(' | '\0' | 'v') {
                f.episode = number(w.text, 4);
                set(&mut marked, i, 1);
                break;
            }
        }
    }

    // The year: bracketed, else right before a release marker (or the end), else the last candidate.
    let candidate = |w: &Word<'_>| w.text.len() == 4 && number(w.text, 4).is_some_and(|n| (1900..=2099).contains(&n));
    let followed_by_marker = |i: usize| match ws.get(i.saturating_add(1)) {
        None => true,
        Some(n) => {
            marked.get(i.saturating_add(1)).copied().unwrap_or(false)
                || lookup(LANGUAGES, n).is_some()
                || lookup(FLAGS, n).is_some()
                || is_extension(n)
        }
    };
    let candidates: Vec<usize> = (0..ws.len()).filter(|&i| ws.get(i).is_some_and(candidate)).collect();
    let bracketed = |i: usize| ws.get(i).is_some_and(|w| matches!(w.before, '(' | '[') && matches!(w.after, ')' | ']'));
    let year_at = candidates
        .iter()
        .rev()
        .find(|&&i| bracketed(i))
        .or_else(|| candidates.iter().rev().find(|&&i| followed_by_marker(i)))
        .or_else(|| candidates.last())
        .copied();
    if let Some(i) = year_at {
        out.year = ws.get(i).and_then(|w| number(w.text, 4)).and_then(|n| i32::try_from(n).ok());
        set(&mut marked, i, 1);
    }

    let kind = if f.season.or(f.episode).is_some() { MainKind::Sonarr } else { MainKind::Radarr };
    out.group = group_of(title, &ws, &marked, kind);

    // Languages and flags count after the first release marker; before one they could be the title.
    let first_marker = marked.iter().position(|m| *m);
    let counts = |i: usize, safe: bool| match first_marker {
        Some(m) => i > m,
        None => safe,
    };
    for (i, w) in ws.iter().enumerate() {
        if let Some(l) = lookup(LANGUAGES, w)
            && counts(i, SAFE_LANGUAGES.contains(&l))
            && !out.languages.iter().any(|x| x == l)
        {
            out.languages.push(l.to_owned());
        }
        let directors = w.is("directors") && ws.get(i.saturating_add(1)).is_some_and(|n| n.is("cut"));
        let flag = if directors { Some("directors-cut") } else { lookup(FLAGS, w) };
        if let Some(fl) = flag
            && counts(i, SAFE_FLAGS.contains(&fl))
            && !out.flags.iter().any(|x| x == fl)
        {
            out.flags.push(fl.to_owned());
        }
    }

    if let Some(text) = first_marker.and_then(|m| title.get(ws.get(m)?.start..)) {
        for l in arr_languages(text, out.group.as_deref(), kind) {
            if !out.languages.contains(&l) {
                out.languages.push(l);
            }
        }
    }
    out.resolution = f.resolution;
    out.source = f.source.map(str::to_owned);
    out.codec = f.codec.map(str::to_owned);
    out.audio = f.audio.map(str::to_owned);
    out.hdr = f.hdr.map(str::to_owned);
    out.season = f.season;
    out.episode = f.episode;
    out.season_pack = f.season.is_some() && f.episode.is_none();
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::filter::quality::{self, Source};

    /// What a title should read as: `""` and `0` mean "not said".
    #[derive(Default)]
    struct E {
        t: &'static str,
        res: u32,
        src: &'static str,
        codec: &'static str,
        audio: &'static str,
        hdr: &'static str,
        group: &'static str,
        year: i32,
        season: u32,
        ep: u32,
        pack: bool,
        langs: &'static [&'static str],
        flags: &'static [&'static str],
    }

    fn opt(s: &str) -> Option<String> {
        (!s.is_empty()).then(|| s.to_owned())
    }

    fn expected(e: &E) -> ParsedRelease {
        ParsedRelease {
            resolution: (e.res != 0).then_some(e.res),
            source: opt(e.src),
            codec: opt(e.codec),
            audio: opt(e.audio),
            hdr: opt(e.hdr),
            group: opt(e.group),
            year: (e.year != 0).then_some(e.year),
            season: (e.season != 0).then_some(e.season),
            episode: (e.ep != 0).then_some(e.ep),
            season_pack: e.pack,
            languages: e.langs.iter().map(|s| (*s).to_owned()).collect(),
            flags: e.flags.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn table() -> Vec<E> {
        vec![
            E {
                t: "Some.Movie.2020.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Show.Name.S01E02.720p.WEB-DL.DDP5.1.H.264-NTb",
                res: 720,
                src: "web-dl",
                codec: "h264",
                audio: "ddp",
                group: "NTb",
                season: 1,
                ep: 2,
                ..E::default()
            },
            E {
                t: "Movie (2019) [2160p] [UHD BluRay] [HDR10] [Atmos]",
                res: 2160,
                src: "bluray",
                audio: "atmos",
                hdr: "hdr10",
                year: 2019,
                ..E::default()
            },
            E { t: "[Group] Title - 05 [1080p].mkv", res: 1080, group: "Group", ep: 5, ..E::default() },
            E {
                t: "Title.2020.MULTi.VFF.1080p.WEB.H265-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h265",
                group: "GRP",
                year: 2020,
                langs: &["multi", "vff", "french"],
                ..E::default()
            },
            E {
                t: "Movie.2018.2160p.UHD.BluRay.REMUX.HDR.HEVC.Atmos-FGT",
                res: 2160,
                src: "remux",
                codec: "h265",
                audio: "atmos",
                hdr: "hdr",
                group: "FGT",
                year: 2018,
                ..E::default()
            },
            E {
                t: "Movie.2018.1080i.HDTV.MPEG2-GRP",
                res: 1080,
                src: "hdtv",
                codec: "mpeg2",
                group: "GRP",
                year: 2018,
                ..E::default()
            },
            E {
                t: "Film.2010.1080p.BluRay.DTS-HD.MA.7.1.x264-DON",
                res: 1080,
                src: "bluray",
                codec: "h264",
                audio: "dts-hd",
                group: "DON",
                year: 2010,
                ..E::default()
            },
            E {
                t: "Film.2010.1080p.BluRay.TrueHD.Atmos.7.1.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                audio: "atmos",
                group: "GRP",
                year: 2010,
                ..E::default()
            },
            E {
                t: "Film.2021.2160p.WEB-DL.DV.HDR10+.HEVC-GRP",
                res: 2160,
                src: "web-dl",
                codec: "h265",
                hdr: "dv",
                group: "GRP",
                year: 2021,
                ..E::default()
            },
            E {
                t: "Film.2021.2160p.WEB-DL.HDR10+.H.265-GRP",
                res: 2160,
                src: "web-dl",
                codec: "h265",
                hdr: "hdr10+",
                group: "GRP",
                year: 2021,
                ..E::default()
            },
            E {
                t: "Film.2021.1080p.WEBRip.x264-RARBG",
                res: 1080,
                src: "webrip",
                codec: "h264",
                group: "RARBG",
                year: 2021,
                ..E::default()
            },
            E { t: "Film.2000.DVDRip.XviD-GRP", src: "dvd", codec: "xvid", group: "GRP", year: 2000, ..E::default() },
            E { t: "Film.2020.CAM.x264-GRP", src: "cam", codec: "h264", group: "GRP", year: 2020, ..E::default() },
            E { t: "Film.2020.HDCAM.x264-GRP", src: "cam", codec: "h264", group: "GRP", year: 2020, ..E::default() },
            E {
                t: "Film.2020.HDTS.x264-GRP",
                src: "telesync",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E { t: "Film.2020.TS.x264-GRP", src: "telesync", codec: "h264", group: "GRP", year: 2020, ..E::default() },
            E {
                t: "Show.S01.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                season: 1,
                pack: true,
                ..E::default()
            },
            E {
                t: "Show.Name.S03E04E05.720p.HDTV.x264-KILLERS",
                res: 720,
                src: "hdtv",
                codec: "h264",
                group: "KILLERS",
                season: 3,
                ep: 4,
                ..E::default()
            },
            E {
                t: "Show.Name.1x02.HDTV.XviD-LOL",
                src: "hdtv",
                codec: "xvid",
                group: "LOL",
                season: 1,
                ep: 2,
                ..E::default()
            },
            E { t: "Show Name Season 2 1080p WEB-DL", res: 1080, src: "web-dl", season: 2, pack: true, ..E::default() },
            E {
                t: "Blade.Runner.2049.2017.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2017,
                ..E::default()
            },
            E {
                t: "The.Italian.Job.2003.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2003,
                ..E::default()
            },
            E {
                t: "Title.2003.ITALIAN.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2003,
                langs: &["italian"],
                ..E::default()
            },
            E {
                t: "Spider-Man.Homecoming.2017.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2017,
                ..E::default()
            },
            E { t: "Spider-Man", ..E::default() },
            E {
                t: "X-Men.Days.of.Future.Past.2014.720p.BluRay.x264-GRP",
                res: 720,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2014,
                ..E::default()
            },
            E {
                t: "Film.2020.PROPER.1080p.WEB.H264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["proper"],
                ..E::default()
            },
            E {
                t: "Film.2020.REPACK.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["repack"],
                ..E::default()
            },
            E {
                t: "Film.2020.EXTENDED.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["extended"],
                ..E::default()
            },
            E {
                t: "Film.2020.Directors.Cut.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["directors-cut"],
                ..E::default()
            },
            E {
                t: "Film.2020.3D.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["3d"],
                ..E::default()
            },
            E {
                t: "Film.2020.UNRATED.REMASTERED.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["unrated", "remastered"],
                ..E::default()
            },
            E {
                t: "Film.2020.READNFO.720p.HDTV.x264-GRP",
                res: 720,
                src: "hdtv",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["readnfo"],
                ..E::default()
            },
            E {
                t: "Film.2020.INTERNAL.720p.BDRip.x264-GRP",
                res: 720,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["internal"],
                ..E::default()
            },
            E {
                t: "Film.2020.LiMiTED.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                flags: &["limited"],
                ..E::default()
            },
            E {
                t: "Film.2020.HYBRID.2160p.UHD.BluRay.x265-GRP",
                res: 2160,
                src: "bluray",
                codec: "h265",
                group: "GRP",
                year: 2020,
                flags: &["hybrid"],
                ..E::default()
            },
            E {
                t: "Film.2019.GERMAN.DL.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2019,
                langs: &["german"],
                ..E::default()
            },
            E {
                t: "Film.2019.FRENCH.1080p.WEB.H264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                group: "GRP",
                year: 2019,
                langs: &["french"],
                ..E::default()
            },
            E {
                t: "Film.2019.TRUEFRENCH.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2019,
                langs: &["truefrench", "french"],
                ..E::default()
            },
            E {
                t: "Film.2019.VOSTFR.720p.HDTV.x264-GRP",
                res: 720,
                src: "hdtv",
                codec: "h264",
                group: "GRP",
                year: 2019,
                langs: &["vostfr"],
                ..E::default()
            },
            E {
                t: "Film.2019.SPANISH.LATINO.1080p.WEB-DL.x264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                group: "GRP",
                year: 2019,
                langs: &["spanish", "latino"],
                ..E::default()
            },
            E {
                t: "Film.2019.NORDIC.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2019,
                langs: &["nordic"],
                ..E::default()
            },
            E {
                t: "Film.2019.DUAL.1080p.WEB-DL.x264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                group: "GRP",
                year: 2019,
                langs: &["dual"],
                ..E::default()
            },
            E {
                t: "Show.S02E05.720p.HDTV.x264-GRP.mkv",
                res: 720,
                src: "hdtv",
                codec: "h264",
                group: "GRP",
                season: 2,
                ep: 5,
                ..E::default()
            },
            E {
                t: "Show.S02E05.720p.HDTV.x264-GRP[rarbg]",
                res: 720,
                src: "hdtv",
                codec: "h264",
                group: "GRP",
                season: 2,
                ep: 5,
                ..E::default()
            },
            E {
                t: "Film.2020.1080p.BluRay.x264-GRP.nzb",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.WEB-DL.DD5.1.H264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                audio: "ac3",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.WEB-DL.DD+5.1.H264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                audio: "ddp",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.WEB-DL.AAC2.0.H264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                audio: "aac",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.BluRay.FLAC.2.0.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                audio: "flac",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.WEB.OPUS.x265-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h265",
                audio: "opus",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.WEB.MP3.x264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                audio: "mp3",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.BluRay.DTS.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                audio: "dts",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.BluRay.AC3.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                audio: "ac3",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.BluRay.DTS.AC3.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                audio: "dts",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.BluRay.AAC.DDP5.1.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                audio: "ddp",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.WEB-DL.AV1-GRP",
                res: 1080,
                src: "web-dl",
                codec: "av1",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.480p.DVDRip.DivX-GRP",
                res: 480,
                src: "dvd",
                codec: "xvid",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2005.1080p.BluRay.VC-1-GRP",
                res: 1080,
                src: "bluray",
                codec: "vc1",
                group: "GRP",
                year: 2005,
                ..E::default()
            },
            E {
                t: "Movie.1999.576p.DVD.MPEG-2-GRP",
                res: 576,
                src: "dvd",
                codec: "mpeg2",
                group: "GRP",
                year: 1999,
                ..E::default()
            },
            E {
                t: "Movie.2020.1920x1080.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.720p50.HDTV.x264-GRP",
                res: 720,
                src: "hdtv",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.4K.WEB-DL.H265-GRP",
                res: 2160,
                src: "web-dl",
                codec: "h265",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.UHD.BluRay.x265-GRP",
                res: 2160,
                src: "bluray",
                codec: "h265",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E { t: "Movie.2020.2160p.4K.BluRay", res: 2160, src: "bluray", year: 2020, ..E::default() },
            E { t: "Movie.1080p", res: 1080, ..E::default() },
            E { t: "", ..E::default() },
            E { t: "   ", ..E::default() },
            E { t: "...---...", ..E::default() },
            E {
                t: "1917.2019.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2019,
                ..E::default()
            },
            E {
                t: "2012.2009.720p.BluRay.x264-GRP",
                res: 720,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2009,
                ..E::default()
            },
            E {
                t: "Movie.(2020).1080p.WEB-DL.x264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E { t: "Film [2015] 720p", res: 720, year: 2015, ..E::default() },
            E {
                t: "Title.2020.S01E01.1080p.WEB.h264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                group: "GRP",
                year: 2020,
                season: 1,
                ep: 1,
                ..E::default()
            },
            E {
                t: "Anime Title - 12 [BD 1080p x265 FLAC]",
                res: 1080,
                src: "bluray",
                codec: "h265",
                audio: "flac",
                ..E::default()
            },
            E {
                t: "[SubsPlease] Show Name - 07 (1080p) [ABCD1234].mkv",
                res: 1080,
                group: "SubsPlease",
                ep: 7,
                ..E::default()
            },
            E {
                t: "[Erai-raws] Show - 03 [1080p][Multiple Subtitle][ABCD]",
                res: 1080,
                group: "Erai-raws",
                ep: 3,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.BluRay.x264.DTS-HD.MA.5.1-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                audio: "dts-hd",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.WEB-DL.DDP5.1.Atmos.H.264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                audio: "atmos",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.WEB-DL.DDP5.1.DV.HDR.H.265-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h265",
                audio: "ddp",
                hdr: "dv",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.2160p.WEB-DL.HDR.H265-GRP",
                res: 2160,
                src: "web-dl",
                codec: "h265",
                hdr: "hdr",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.2160p.WEB-DL.HLG.H265-GRP",
                res: 2160,
                src: "web-dl",
                codec: "h265",
                hdr: "hlg",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.2160p.WEB-DL.Dolby.Vision.HDR10.H265-GRP",
                res: 2160,
                src: "web-dl",
                codec: "h265",
                hdr: "dv",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.2160p.WEB-DL.HDR10Plus.H265-GRP",
                res: 2160,
                src: "web-dl",
                codec: "h265",
                hdr: "hdr10+",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.REMUX.AVC.DTS-HD.MA.5.1-GRP",
                res: 1080,
                src: "remux",
                codec: "h264",
                audio: "dts-hd",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.BDRemux.1080p.x264-GRP",
                res: 1080,
                src: "remux",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.1080p.Blu-ray.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie.2020.720p.BRRip.XviD-GRP",
                res: 720,
                src: "bluray",
                codec: "xvid",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Show.S10E100.1080p.WEB.h264-GRP",
                res: 1080,
                src: "web-dl",
                codec: "h264",
                group: "GRP",
                season: 10,
                ep: 100,
                ..E::default()
            },
            E {
                t: "Show.S01E01-E03.720p.HDTV.x264-GRP",
                res: 720,
                src: "hdtv",
                codec: "h264",
                group: "GRP",
                season: 1,
                ep: 1,
                ..E::default()
            },
            E {
                t: "Show.S01.E02.720p.HDTV.x264-GRP",
                res: 720,
                src: "hdtv",
                codec: "h264",
                group: "GRP",
                season: 1,
                ep: 2,
                ..E::default()
            },
            E {
                t: "Complete.Series.S01-S05.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                season: 1,
                pack: true,
                ..E::default()
            },
            E { t: "Show.Episode.5.720p", res: 720, ep: 5, ..E::default() },
            E { t: "Movie.WEB.1080p.x264-GRP", res: 1080, src: "web-dl", codec: "h264", group: "GRP", ..E::default() },
            E { t: "Movie.2020.PDTV.x264-GRP", src: "hdtv", codec: "h264", group: "GRP", year: 2020, ..E::default() },
            E { t: "Movie.2020.VHSRip.XviD-GRP", src: "vhs", codec: "xvid", group: "GRP", year: 2020, ..E::default() },
            E {
                t: "Movie_2020_1080p_BluRay_x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Movie 2020 1080p BluRay x264 - GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                year: 2020,
                ..E::default()
            },
            E {
                t: "Café.Society.2016.1080p.BluRay.x264-GRP",
                res: 1080,
                src: "bluray",
                codec: "h264",
                group: "GRP",
                year: 2016,
                ..E::default()
            },
            E { t: "Film.2020.1080p.WEB-DL-GRP", res: 1080, src: "web-dl", group: "GRP", year: 2020, ..E::default() },
            E { t: "Film.2020.1080p.WEB-DL", res: 1080, src: "web-dl", year: 2020, ..E::default() },
            E {
                t: "Film.2020.1080p.BluRay.DTS-HD",
                res: 1080,
                src: "bluray",
                audio: "dts-hd",
                year: 2020,
                ..E::default()
            },
        ]
    }

    #[test]
    fn real_world_names_read_as_expected() {
        let mut bad = Vec::new();
        for e in table() {
            let got = parse(e.t);
            if got != expected(&e) {
                bad.push(format!("{:?}\n   got      {got:?}\n   expected {:?}", e.t, expected(&e)));
            }
        }
        assert!(bad.is_empty(), "{} of {} differ:\n{}", bad.len(), table().len(), bad.join("\n"));
    }

    #[test]
    fn the_table_is_big_enough() {
        assert!(table().len() >= 80);
    }

    #[test]
    fn upper_and_lower_case_read_the_same_except_the_groups_spelling() {
        for e in table() {
            let (u, l) = (parse(&e.t.to_uppercase()), parse(&e.t.to_lowercase()));
            let norm = |mut p: ParsedRelease| {
                p.group = p.group.map(|g| g.to_lowercase());
                p
            };
            assert_eq!(norm(u), norm(l), "{}", e.t);
        }
    }

    #[test]
    fn what_a_poster_adds_is_not_the_group() {
        // An upgrade loop must not block the group "xpost": that leaves out every repost of any group
        // and none of the group behind the loop.
        for (title, group) in [
            ("Show.S01E05.1080p.WEB.h264-GRP-xpost", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP-Obfuscated.mkv", Some("GRP")),
            ("Show.S01E05.1080p.WEB.h264-GRP-xpost-postbot", Some("GRP")),
            ("[Group] Show - 05 [1080p][ABCD1234]-xpost", Some("Group")),
            ("Show.S01E05.1080p.WEB.h264-xpost", None),
        ] {
            assert_eq!(parse(title).group.as_deref(), group, "{title}");
            if group != Some("Group") {
                assert_eq!(crate::arr::models::release_group_of(title).as_deref().filter(|g| *g == "xpost"), None);
            }
        }
    }

    /// The words that Radarr and Sonarr read as a language, not only the written-out ones.
    #[test]
    fn short_language_words_count() {
        for (title, languages) in [
            ("Film.2019.GER.DL.1080p.BluRay.x264-GRP", vec!["german"]),
            ("Show.S01E02.PL.1080p.WEB.h264-GRP", vec!["polish"]),
            ("Film.2019.ITA.ENG.1080p.BluRay.x264-GRP", vec!["italian", "english"]),
            ("Film.2019.VFQ.1080p.WEB.h264-GRP", vec!["vfq", "french"]),
            ("Film.2019.Dublado.1080p.WEB.h264-GRP", vec!["brazilian"]),
            // Neither a word of the title nor the group is a language.
            ("The.Polish.Bride.1998.1080p.WEB.h264-GRP", vec![]),
            ("Film.2019.1080p.WEB.h264-GreekTeam", vec![]),
            ("The French Dispatch", vec![]),
        ] {
            assert_eq!(parse(title).languages, languages, "{title}");
        }
    }

    #[test]
    fn a_group_is_no_tag_and_no_extension() {
        for (title, group) in [
            ("Film.2019.1080p.WEB.h264-GRP-GER", Some("GRP")),
            ("Film.2019.1080p.WEB.h264-GRP.part01.rar", Some("GRP")),
            ("Film.2019.Raw-HD-GRP", Some("GRP")),
            ("Film.2019.1080p.BluRay.VC-1-GRP", Some("GRP")),
            ("[Group] Show - 05 [1080p]-EXTRA", Some("Group")),
            ("Show - 05 [1080p]", None),
            ("Film.2019.1080p.WEB.h264-ES", None),
        ] {
            assert_eq!(parse(title).group.as_deref(), group, "{title}");
        }
    }

    #[test]
    fn long_titles_and_odd_input_are_safe() {
        assert_eq!(parse(&"a".repeat(MAX_TITLE + 1)), ParsedRelease::default());
        let long = format!("{}1080p", "x.".repeat(MAX_TITLE / 2 - 4));
        let _ = parse(&long);
        for t in [
            "\0",
            "-",
            "[",
            "]",
            "[]",
            "[]]",
            "((",
            "+",
            "++",
            "S",
            "s1e",
            "S99999E99999",
            "1x",
            "x1",
            "99999999999999999999p",
            "é",
            "\u{202e}1080p",
            "1080p1080p1080p",
            "S01E",
            "season",
            "season 99999999999",
            "episode",
        ] {
            let _ = parse(t);
        }
    }

    /// A small deterministic generator (no extra dependency).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 33
        }
    }

    #[test]
    fn random_text_never_panics() {
        let pieces = [
            ".",
            " ",
            "-",
            "_",
            "[",
            "]",
            "(",
            ")",
            "+",
            "x264",
            "1080p",
            "S01E02",
            "2020",
            "WEB-DL",
            "DTS",
            "HD",
            "é",
            "日本",
            "\u{1F600}",
            "0",
            "9",
            "e",
            "s",
            "x",
            "multi",
            "-GRP",
            ".mkv",
            "4K",
        ];
        let mut g = Lcg(7);
        for _ in 0..20_000 {
            let n = (g.next() % 24) as usize;
            let s: String = (0..n).map(|_| pieces[(g.next() as usize) % pieces.len()]).collect();
            let _ = parse(&s);
        }
        for _ in 0..2_000 {
            let n = (g.next() % 300) as usize;
            let bytes: Vec<u8> = (0..n).map(|_| g.next() as u8).collect();
            let _ = parse(&String::from_utf8_lossy(&bytes));
        }
    }

    /// Where the *arr's parser reads a quality, this reader must not say something else.
    #[test]
    fn it_agrees_with_the_arr_quality_parser_where_that_reads_a_quality() {
        let mut compared = 0;
        for e in table() {
            let Some(q) = quality::parse(e.t, MainKind::Radarr).quality else { continue };
            let mine = parse(e.t);
            compared += 1;
            // At 480p the *arr also files the names whose resolution it does not know (`720p50`, a lone `4K`).
            if q.resolution > 480 && mine.resolution.is_some() {
                assert_eq!(mine.resolution, Some(q.resolution), "{}", e.t);
            }
            let theirs = match q.source {
                Source::Cam => "cam",
                Source::Telesync => "telesync",
                Source::Hdtv | Source::RawHd => "hdtv",
                Source::WebDl => "web-dl",
                Source::WebRip => "webrip",
                Source::Bluray | Source::BrDisk => "bluray",
                Source::Remux => "remux",
                Source::Dvd => "dvd",
                other => panic!("{}: {other:?}", e.t),
            };
            if let Some(s) = mine.source.as_deref() {
                assert_eq!(s, theirs, "{}", e.t);
            }
        }
        assert!(compared >= 30, "the cross-check compared only {compared} titles");
    }
}
