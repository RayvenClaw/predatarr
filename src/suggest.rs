//! Clean names, folders and posters proposed for saved NZBs (docs/specs/nzb-library.md, Suggestions).
//!
//! A release name like `The.Show.2019.S01E02.German.DL.1080p.WEB.h264-GRP` becomes `The Show S01E02
//! 1080p WEB-DL`. Nothing here changes anything: the caller shows the proposal and the user chooses.
//! The quality comes from the filter's title parser; the title is whatever stands before the first
//! marker (year, season and episode, resolution, source, codec, language tag, release flag).

use crate::arr::MainKind;
use crate::filter::quality::{self, Source};
use crate::filter::title;

/// What a release name says, as far as it can be told for sure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub title: String,
    pub year: Option<i32>,
    pub kind: Kind,
    /// `S01E02`, `S01E02-E04`, `S01` or a date `2024-05-12`, for a series.
    pub episode: Option<String>,
    /// `1080p WEB-DL`, when the parser knows it.
    pub quality: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Movie,
    Series,
    /// A title was found, but neither a year nor an episode: left alone.
    Unknown,
}

/// What a bulk rule does with movies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovieFolders {
    /// Movies stay where they are.
    None,
    /// One folder per release year, `Movies 2019`.
    Year,
}

const MAX_TITLE_CHARS: usize = 120;

/// Words that end the title when they follow at least one title word.
const MARKERS: &[&str] = &[
    "german",
    "deutsch",
    "english",
    "french",
    "multi",
    "multi2",
    "dual",
    "dl",
    "dubbed",
    "subbed",
    "ac3",
    "eac3",
    "dts",
    "dtshd",
    "aac",
    "flac",
    "truehd",
    "atmos",
    "x264",
    "x265",
    "h264",
    "h265",
    "hevc",
    "avc",
    "xvid",
    "divx",
    "bluray",
    "bdrip",
    "brrip",
    "bd",
    "webrip",
    "webdl",
    "web",
    "web-dl",
    "hdtv",
    "pdtv",
    "dvdrip",
    "dvd",
    "dvdscr",
    "remux",
    "uhd",
    "hdr",
    "hdr10",
    "dv",
    "sdr",
    "proper",
    "repack",
    "internal",
    "limited",
    "extended",
    "unrated",
    "remastered",
    "complete",
    "nfo",
    "readnfo",
    "hdrip",
    "cam",
    "ts",
    "tc",
    "amzn",
    "nf",
    "dsnp",
    "hmax",
    "4k",
    "staffel",
    "season",
    "saison",
];

fn is_year(t: &str) -> Option<i32> {
    let b = t.as_bytes();
    (b.len() == 4 && b.iter().all(u8::is_ascii_digit) && matches!(&b[..2], b"19" | b"20")).then(|| t.parse().ok())?
}

fn is_resolution(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    let Some(n) = t.strip_suffix(['p', 'i']) else { return false };
    n.len() >= 3 && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit())
}

/// `S01E02`, `S01E02E03`, `S01E02-E04`, `S01`: season and the episodes, as written, upper-cased.
fn episode_token(t: &str) -> Option<String> {
    let u = t.to_ascii_uppercase();
    let rest = u.strip_prefix('S')?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return None;
    }
    let tail = &rest[digits..];
    let ok = tail.is_empty()
        || (tail.starts_with('E')
            && tail.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'E' | b'-'))
            && tail.bytes().any(|b| b.is_ascii_digit()));
    if !ok || tail.ends_with(['-', 'E']) {
        return None;
    }
    Some(u)
}

/// `1x02`: the other common spelling.
fn x_token(t: &str) -> Option<String> {
    let (s, e) = t.to_ascii_lowercase().split_once('x').map(|(a, b)| (a.to_owned(), b.to_owned()))?;
    let good = |v: &str, max: usize| (1..=max).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit());
    if !(good(&s, 2) && good(&e, 3) && e.len() >= 2) {
        return None;
    }
    Some(format!("S{:02}E{:02}", s.parse::<u32>().ok()?, e.parse::<u32>().ok()?))
}

fn is_two_digits(t: &str, max: u32) -> Option<u32> {
    (t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit()))
        .then(|| t.parse().ok())
        .flatten()
        .filter(|n| (1..=max).contains(n))
}

/// Drops brackets around a word.
fn strip(t: &str) -> &str {
    t.trim_matches(['(', ')', '[', ']', '{', '}'])
}

fn quality_label(title: &str) -> Option<String> {
    // Radarr takes a file's extension for a quality (`.wmv` is SDTV); in a name it says nothing.
    let title = title::without_extension(title, MainKind::Radarr);
    let q = quality::parse(title, MainKind::Radarr).quality?;
    use Source::*;
    let src = match q.source {
        Hdtv => "HDTV",
        WebDl => "WEB-DL",
        WebRip => "WEBRip",
        Bluray => "BluRay",
        Remux => "Remux",
        // Named by the source alone, whatever resolution the *arr files them under.
        Workprint | Cam | Telesync | Telecine | Screener | Regional | Dvd | DvdR | RawHd | BrDisk => {
            return Some(q.name(MainKind::Radarr).to_owned());
        }
    };
    Some(format!("{}p {src}", q.resolution))
}

/// Reads a release name. `None` when there is no title to be sure of.
pub fn read(release: &str) -> Option<Read> {
    // A `{{key}}` is not part of any name; neither is an extension.
    let release = release.split("{{").next().unwrap_or(release).trim();
    let release = [".nzb", ".mkv", ".mp4", ".avi"]
        .iter()
        .find_map(|e| {
            release
                .len()
                .checked_sub(e.len())
                .and_then(|at| release.get(at..))
                .filter(|t| t.eq_ignore_ascii_case(e))
                .map(|_| &release[..release.len() - e.len()])
        })
        .unwrap_or(release);
    let tokens: Vec<&str> = release.split(['.', '_', ' ']).filter(|t| !t.is_empty()).collect();
    // A leading `[Group]` is not the title.
    let skip = tokens.iter().take_while(|t| t.starts_with('[') && t.ends_with(']')).count();
    let tokens = &tokens[skip..];

    let mut title_words: Vec<&str> = Vec::new();
    let mut year = None;
    let mut episode = None;
    for (i, raw) in tokens.iter().enumerate() {
        let t = strip(raw);
        let found_year = is_year(t);
        let ep = episode_token(t).or_else(|| x_token(t));
        let marker =
            !title_words.is_empty() && (is_resolution(t) || MARKERS.contains(&t.to_ascii_lowercase().as_str()));
        if !title_words.is_empty() && (found_year.is_some() || ep.is_some()) || marker {
            year = found_year;
            if let Some(ep) = ep {
                episode = Some(ep);
            } else if let (Some(y), Some(m), Some(d)) = (
                found_year,
                tokens.get(i + 1).and_then(|t| is_two_digits(t, 12)),
                tokens.get(i + 2).and_then(|t| is_two_digits(t, 31)),
            ) {
                episode = Some(format!("{y}-{m:02}-{d:02}"));
                year = None;
            }
            // A year after the episode marker is not a title year; one before it is kept.
            break;
        }
        title_words.push(t);
    }
    // `Title.2019.S01E02`: the year came first, the episode follows it.
    if year.is_some() && episode.is_none() {
        let from = tokens.iter().position(|t| is_year(strip(t)) == year).unwrap_or(0) + 1;
        episode = tokens[from.min(tokens.len())..].iter().find_map(|t| episode_token(strip(t)));
    }
    let title: String =
        title_words.iter().map(|w| w.trim_matches('-')).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let title: String = title.chars().filter(|c| !c.is_control()).take(MAX_TITLE_CHARS).collect();
    let title = title.trim().to_owned();
    if title_words.first().is_some_and(|w| is_resolution(w))
        || title.chars().filter(|c| c.is_alphanumeric()).count() < 2
    {
        return None;
    }
    let kind = match (&episode, year) {
        (Some(_), _) => Kind::Series,
        (None, Some(_)) => Kind::Movie,
        (None, None) => Kind::Unknown,
    };
    Some(Read { title, year, kind, episode, quality: quality_label(&tokens.join(".")) })
}

impl Read {
    /// The name to propose, `None` when the kind is unknown (nothing to be sure of).
    pub fn display_name(&self) -> Option<String> {
        let mut name = self.title.clone();
        match self.kind {
            Kind::Unknown => return None,
            Kind::Movie => {
                if let Some(y) = self.year {
                    name.push_str(&format!(" ({y})"));
                }
            }
            Kind::Series => {
                if let Some(e) = &self.episode {
                    name.push(' ');
                    name.push_str(e);
                }
            }
        }
        if let Some(q) = &self.quality {
            name.push(' ');
            name.push_str(q);
        }
        Some(name)
    }

    /// The folder name this release belongs in: the series' title, or for movies the rule's choice.
    pub fn folder_name(&self, movies: MovieFolders) -> Option<String> {
        match (self.kind, movies) {
            (Kind::Series, _) => Some(self.title.clone()),
            (Kind::Movie, MovieFolders::Year) => self.year.map(|y| format!("Movies {y}")),
            _ => None,
        }
    }
}

/// Which episode or film a release name is, the same for every release of it: the title's letters
/// and digits, then the episode (`S01E02`, `S01E02-E04`, a date) for a series or the year for a
/// film. `None` when the name says neither, or names a whole season (no one episode to be).
/// The key carries the title, so it is only ever stored as a keyed digest, never as it is.
pub fn item_key(release: &str) -> Option<String> {
    let r = read(release)?;
    let title = key(&r.title);
    if title.is_empty() {
        return None;
    }
    match r.kind {
        Kind::Series => Some(format!("tv:{title}:{}", canonical_episode(r.episode.as_deref()?)?)),
        Kind::Movie => Some(format!("movie:{title}:{}", r.year?)),
        Kind::Unknown => None,
    }
}

/// `S1E2`, `S01E02` and `1x02` the same way: `S01E02`; a range `S01E02E03` or `S01E02-E04` as
/// `S01E02-E04` (first and last); a date as it is; a season alone is `None`.
fn canonical_episode(e: &str) -> Option<String> {
    if e.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return Some(e.to_owned());
    }
    let rest = e.strip_prefix('S')?;
    let mut parts = rest.split(['E', '-']).filter(|p| !p.is_empty());
    let season: u32 = parts.next()?.parse().ok()?;
    let eps: Vec<u32> = parts.map(str::parse).collect::<Result<_, _>>().ok()?;
    let first = *eps.first()?;
    let last = *eps.last()?;
    Some(if last == first { format!("S{season:02}E{first:02}") } else { format!("S{season:02}E{first:02}-E{last:02}") })
}

/// What two folder or title names must share to be the same: letters and digits, lower case.
pub fn key(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_keys_name_the_episode_or_film_not_the_release() {
        let a = item_key("The.Show.2019.S01E02.German.DL.1080p.WEB.h264-GRP");
        assert_eq!(a.as_deref(), Some("tv:theshow:S01E02"));
        assert_eq!(item_key("The Show S1E2 720p HDTV x264-OTHER"), a);
        assert_eq!(item_key("The.Show.1x02.HDTV"), a);
        assert_eq!(item_key("The.Show.S01E02E03.1080p").as_deref(), Some("tv:theshow:S01E02-E03"));
        assert_eq!(item_key("The.Show.S01.1080p.WEB"), None, "a whole season");
        assert_eq!(item_key("Some.Movie.2020.1080p.BluRay.x264-GRP").as_deref(), Some("movie:somemovie:2020"));
        assert_eq!(item_key("Some Movie (2020) 2160p UHD"), item_key("Some.Movie.2020.1080p.BluRay.x264-GRP"));
        assert_ne!(item_key("Some.Movie.2021.1080p"), item_key("Some.Movie.2020.1080p"));
        assert_eq!(item_key("Untitled.1080p.WEB"), None);
        assert_eq!(item_key("The.Daily.Show.2024.05.12.720p").as_deref(), Some("tv:thedailyshow:2024-05-12"));
    }

    fn name(r: &str) -> Option<String> {
        read(r)?.display_name()
    }

    #[test]
    fn series_episode() {
        assert_eq!(
            name("The.Show.2019.S01E02.German.DL.1080p.WEB.h264-GRP").as_deref(),
            Some("The Show S01E02 1080p WEB-DL")
        );
        assert_eq!(name("Some_Show_S03E10_720p_HDTV_x264-ABC").as_deref(), Some("Some Show S03E10 720p HDTV"));
    }

    #[test]
    fn season_pack_and_range() {
        assert_eq!(name("Show.Name.S02.1080p.BluRay.x264-GRP").as_deref(), Some("Show Name S02 1080p BluRay"));
        assert_eq!(name("Show.Name.S01E01-E03.720p.HDTV.x264-X").as_deref(), Some("Show Name S01E01-E03 720p HDTV"));
        assert_eq!(name("Show Name 2x05 720p HDTV").as_deref(), Some("Show Name S02E05 720p HDTV"));
    }

    #[test]
    fn movie_with_year() {
        let r = read("The.Great.Film.2019.GERMAN.DL.2160p.UHD.BluRay.x265-GRP").unwrap();
        assert_eq!((r.title.as_str(), r.year, r.kind), ("The Great Film", Some(2019), Kind::Movie));
        assert_eq!(r.display_name().as_deref(), Some("The Great Film (2019) 2160p BluRay"));
        assert_eq!(r.folder_name(MovieFolders::None), None);
        assert_eq!(r.folder_name(MovieFolders::Year).as_deref(), Some("Movies 2019"));
    }

    #[test]
    fn a_title_that_starts_with_a_year() {
        let r = read("1917.2019.1080p.BluRay.x264-GRP").unwrap();
        assert_eq!((r.title.as_str(), r.year), ("1917", Some(2019)));
        let r = read("2012.2009.1080p.BluRay.x264-GRP").unwrap();
        assert_eq!((r.title.as_str(), r.year), ("2012", Some(2009)));
    }

    #[test]
    fn group_prefix_key_and_extension() {
        assert_eq!(
            name("[GRP] Cool.Anime.S01E05.720p.WEB-DL{{secret}}.nzb").as_deref(),
            Some("Cool Anime S01E05 720p WEB-DL")
        );
    }

    #[test]
    fn dated_episode_is_a_series() {
        let r = read("Daily.Talk.2024.05.12.720p.HDTV.x264-X").unwrap();
        assert_eq!(r.kind, Kind::Series);
        assert_eq!(r.episode.as_deref(), Some("2024-05-12"));
    }

    #[test]
    fn unknown_kind_is_left_alone() {
        assert_eq!(name("some.random.upload.1080p.x264"), None);
        assert!(read("").is_none());
        assert!(read("1080p.x264").is_none());
    }

    #[test]
    fn the_proposal_is_stable() {
        for (release, proposal) in [
            ("The.Show.2019.S01E02.German.DL.1080p.WEB.h264-GRP", "The Show S01E02 1080p WEB-DL"),
            ("The.Great.Film.2019.GERMAN.DL.2160p.UHD.BluRay.x265-GRP", "The Great Film (2019) 2160p BluRay"),
            ("Show.Name.S02.1080p.BluRay.x264-GRP", "Show Name S02 1080p BluRay"),
            ("The.Film.2019.1080p.BluRay.REMUX.AVC-GRP", "The Film (2019) 1080p Remux"),
            ("The.Film.2019.COMPLETE.UHD.BLURAY-GRP", "The Film (2019) BR-DISK"),
            ("The.Film.1999.PAL.DVD9-GRP", "The Film (1999) DVD-R"),
            ("The.Film.2005.DVDSCR.XviD-GRP", "The Film (2005) DVDSCR"),
            ("The.Film.2001.R5.LiNE.XviD-GRP", "The Film (2001) REGIONAL"),
            ("The.Film.2019.TELECINE.x264-GRP", "The Film (2019) TELECINE"),
            ("The.Film.2019.WORKPRINT.XviD-GRP", "The Film (2019) WORKPRINT"),
            ("Show.Name.S01E01.1080i.HDTV.MPEG2-GRP", "Show Name S01E01 Raw-HD"),
            // The extension of a file is no quality.
            ("The Film 2019.wmv", "The Film (2019)"),
            ("The.Film.2019.1080p.ts", "The Film (2019) 1080p HDTV"),
            ("The.Film.2019.x265.m2ts", "The Film (2019)"),
        ] {
            let once = name(release).unwrap();
            assert_eq!(once, proposal, "{release}");
            assert_eq!(name(&once).as_deref(), Some(once.as_str()), "{once}");
        }
    }

    #[test]
    fn keys_ignore_case_and_punctuation() {
        assert_eq!(key("Mr. Robot"), key("mr robot"));
        assert_ne!(key("Movies 2019"), key("Movies 2020"));
    }
}
