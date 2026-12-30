//! What a custom format reads of a release besides its title, quality, group and size
//! (docs/specs/release-filter.md §6.5–6.8): the languages the *arr will decide on, its indexer
//! flags, Sonarr's release type, Radarr's edition and year. Each is the *arr's value or `None`
//! when predatarr cannot be sure.
//!
//! The flags and the numbering patterns follow those of Sonarr and Radarr, Copyright 2010-2025 their
//! contributors, GPL-3.0 (THIRD-PARTY.md).

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, OnceLock};

use fancy_regex::Regex;

use super::language::{self, Lang, MediaFacts};
use super::{Version, title};
use crate::arr::MainKind;

/// The facts of one release. Part of the custom-format memo key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Facts {
    pub languages: Option<Vec<Lang>>,
    /// Why `languages` is unknown, when the formats need them.
    pub languages_unknown: Option<language::Unsure>,
    /// The item's original language, for an `Original` language condition.
    pub original: Option<Lang>,
    /// The *arr's `IndexerFlags` bits.
    pub flags: Option<u32>,
    /// Sonarr's `ReleaseType`: 1 single episode, 2 multi-episode, 3 season pack, 0 unknown.
    pub release_type: Option<i64>,
    /// Radarr's parsed edition, "" when there is none.
    pub edition: Option<String>,
    /// Radarr: the year in the title, else the movie's.
    pub year: Option<i32>,
}

/// The library's episode titles of one series: Sonarr drops the language words of a release that are its
/// episode's title.
#[derive(Debug, Clone, Default)]
pub struct EpisodeTitles {
    /// By Sonarr's own season and episode.
    titles: HashMap<(u32, u32), String>,
    /// For the numbers releases give where the scene counts otherwise: the episodes they may mean.
    released: HashMap<(u32, u32), Vec<(u32, u32)>>,
    /// The episodes releases do not give by their own number, or not only.
    renumbered: HashSet<(u32, u32)>,
    any: OnceLock<AnyEpisode>,
}

/// What an absolute number needs, which may be any episode's.
#[derive(Debug, Clone)]
struct AnyEpisode {
    /// Episodes beside the specials.
    count: usize,
    naming_a_language: Vec<String>,
}

impl EpisodeTitles {
    pub fn insert(&mut self, season: u32, episode: u32, title: String) {
        self.titles.insert((season, episode), title);
        self.any.take();
    }

    /// Releases give the episode by `numbers` (what Sonarr searches it by), not by its own.
    pub fn renumber(&mut self, own: (u32, u32), numbers: &[(u32, u32)]) {
        self.renumbered.insert(own);
        for n in numbers {
            self.released.entry(*n).or_default().push(own);
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The titles of the episodes a release's number may mean, `None` when one is not known.
    fn released_as(&self, number: (u32, u32)) -> Option<Vec<String>> {
        let own = (!self.renumbered.contains(&number)).then_some(number).filter(|n| self.titles.contains_key(n));
        let others = self.released.get(&number).into_iter().flatten().copied();
        let titles: Option<Vec<String>> = own.into_iter().chain(others).map(|n| self.titles.get(&n).cloned()).collect();
        titles.filter(|t| !t.is_empty())
    }

    /// The titles whose language words may be the release's, `None` when they are not all known.
    fn of(&self, e: &Episodes) -> Option<Vec<String>> {
        if let Some(season) = e.season {
            let titles: Option<Vec<_>> = e.numbers.iter().map(|n| self.released_as((season, *n))).collect();
            return Some(titles?.concat());
        }
        let any = self.any.get_or_init(|| {
            let mut naming: Vec<String> =
                self.titles.values().filter(|t| language::names_one(MainKind::Sonarr, t)).cloned().collect();
            naming.sort_unstable();
            naming.dedup();
            AnyEpisode { count: self.titles.keys().filter(|(s, _)| *s > 0).count(), naming_a_language: naming }
        });
        // A number past the last one is an episode the library does not have yet.
        let known = usize::try_from(*e.numbers.last()?).is_ok_and(|last| last <= any.count);
        known.then(|| any.naming_a_language.clone())
    }
}

/// Where the facts come from.
pub struct Source<'a> {
    pub kind: MainKind,
    pub version: Option<Version>,
    /// The title the *arr receives (after a rename).
    pub title: &'a str,
    /// The release's feed attributes as the proxy passes them on.
    pub attrs: &'a [(String, String)],
    /// Whether the *arr reads the feed as Torznab (else Newznab).
    pub torrent: bool,
    pub media: Option<&'a MediaFacts>,
    /// Sonarr: the series' episode titles, if the item is known.
    pub episode_titles: Option<&'a EpisodeTitles>,
    /// The indexer's multi-language setting in the *arr, if known.
    pub multi: Option<&'a [Lang]>,
}

/// Which facts an instance's formats read; the others are left unknown, not worked out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Needs {
    pub languages: bool,
    pub release_type: bool,
    pub edition: bool,
    pub year: bool,
}

impl Needs {
    pub const ALL: Self = Self { languages: true, release_type: true, edition: true, year: true };
}

/// The episode titles a Sonarr release's languages may depend on, `None` when they are not all known.
pub fn episode_titles(s: &Source<'_>, episodes: Option<&Episodes>) -> Option<Vec<String>> {
    match episodes? {
        // A season pack names no episode, so no episode title can drop a language.
        e if e.full_season => Some(Vec::new()),
        e => s.episode_titles?.of(e),
    }
}

/// The facts `needs` asks for.
pub fn gather(s: &Source<'_>, needs: Needs) -> Facts {
    let wants_episodes = s.kind == MainKind::Sonarr && (needs.release_type || needs.languages);
    let episodes = wants_episodes.then(|| episodes_since(s.title, s.version)).flatten();
    let langs = needs.languages.then(|| languages(s, episodes.as_ref()));
    Facts {
        languages_unknown: langs.as_ref().and_then(|l| l.as_ref().err().copied()),
        languages: langs.and_then(Result::ok),
        original: s.media.and_then(|m| m.original),
        flags: Some(flags(s.kind, s.torrent, s.attrs)),
        release_type: episodes.as_ref().filter(|_| needs.release_type).map(Episodes::release_type),
        edition: (needs.edition && s.kind == MainKind::Radarr).then(|| edition(s.title, s.version)).flatten(),
        year: (needs.year && s.kind == MainKind::Radarr).then(|| year(s.title, s.media)).flatten(),
    }
}

fn languages(s: &Source<'_>, episodes: Option<&Episodes>) -> Result<Vec<Lang>, language::Unsure> {
    let titles = episode_titles(s, episodes);
    let indexer = language::from_attrs(
        s.kind,
        s.torrent,
        s.attrs.iter().filter(|(k, _)| k.eq_ignore_ascii_case("language")).map(|(_, v)| v.as_str()),
    );
    language::decide_why(&language::Inputs {
        kind: s.kind,
        version: s.version,
        title: s.title,
        indexer: &indexer,
        media: s.media,
        episode_titles: titles.as_deref(),
        multi: s.multi,
    })
}

/// `TorznabRssParser.GetFlags` on the attributes the proxy passes on. Newznab feeds give the *arr
/// no flags (spec §13 P8).
pub fn flags(kind: MainKind, torrent: bool, attrs: &[(String, String)]) -> u32 {
    if !torrent {
        return 0;
    }
    let first = |name: &str| attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    let factor = |name: &str| first(name).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0);
    let tag = |t: &str| attrs.iter().any(|(k, v)| k.eq_ignore_ascii_case("tag") && v.eq_ignore_ascii_case(t));
    // (freeleech, halfleech, double upload, internal, scene, freeleech75, freeleech25)
    let bits: [u32; 7] = match kind {
        MainKind::Radarr => [1, 2, 4, 32, 128, 256, 512],
        MainKind::Sonarr => [1, 2, 4, 8, 16, 32, 64],
    };
    let (down, up) = (factor("downloadvolumefactor"), factor("uploadvolumefactor"));
    let mut f = 0;
    for (on, bit) in [
        (down == 0.0, bits[0]),
        (down == 0.5, bits[1]),
        (up == 2.0, bits[2]),
        (tag("internal"), bits[3]),
        (tag("scene"), bits[4]),
        (down == 0.25, bits[5]),
        (down == 0.75, bits[6]),
    ] {
        if on {
            f |= bit;
        }
    }
    f
}

/// Season and episode numbers of a Sonarr title, in the forms predatarr reads for sure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Episodes {
    pub season: Option<u32>,
    pub numbers: Vec<u32>,
    pub full_season: bool,
    /// The season beside an absolute number (`Name S2 - 05`), which Sonarr leaves in the name.
    name_season: Option<u32>,
}

impl Episodes {
    /// The season the release says it is for, whether or not Sonarr reads it.
    pub fn named_season(&self) -> Option<u32> {
        self.season.or(self.name_season)
    }

    /// `ParsedEpisodeInfo.ReleaseType`.
    fn release_type(&self) -> i64 {
        match self.numbers.len() {
            0 if self.full_season => 3,
            0 => 0,
            1 => 1,
            _ => 2,
        }
    }
}

fn re(src: &str) -> Regex {
    Regex::new(src).expect("pattern compiles")
}

// No lookarounds: fancy-regex then hands these to the regex crate's fast engines. The *arr's
// `(?<![a-z0-9])…(?![a-z0-9])` boundaries are checked in `standalone`.
static SXXEYY: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)S(?<s>\d{1,3})(?<e>(?:[-_. ]?E\d{1,4})+)(?:v\d|-(?<to>\d{1,4}))?"));
static SEASON: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)S(?<s>\d{1,3})"));
static ABSOLUTE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\[[^\]]+\][ _.]?[^\[\]]+? - (?<a>\d{2,4})(?:-(?<b>\d{2,4}))?(?:v\d)? [\[(]"));
static OTHER_NUMBERING: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)\d{1,2}x\d{2,3}|E\d{2,4}|Ep?\.? ?\d{1,4}|Season|Saison|Staffel|Temporada|Complete|(?:Series|Stagione)[-_. ]?\d+|",
        r"(?:19|20)\d{2}[-_. ]\d{2}[-_. ]\d{2}"
    ))
});
/// The part of a miniseries. It counts where no episode is named, or one with one digit (`S1E5`).
static PART: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)Part(?:\W?\d+|[-._ ](?:One|Two|Three|Four|Five|Six|Seven|Eight|Nine))"));
/// What Sonarr takes out of a name before it looks for numbers (`SimpleTitleRegex`).
static TECHNICAL: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)(?:480|540|576|720|1080|2160)[ip]|[xh][\W_]?26[45]|DD\W?5\W1|848x480|1280x720|1920x1080|3840x2160|4096x2160|",
        r"\b(?:8|10)b(?:it)?\b|10-bit"
    ))
});
/// A number where Sonarr's anime patterns find an episode.
static LOOSE_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"[-_. (#]\d{2,4}(?:\D|$)"));
/// A checksum at the end, which brings patterns that count any number.
static CHECKSUM: LazyLock<Regex> = LazyLock::new(|| re(r"[(\[]\w{8}[)\]]\s*$"));

fn glued(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric())
}

/// One match of a numbering pattern, standing alone (no letter or digit right before or after).
struct Hit {
    start: usize,
    end: usize,
    /// The named groups of the numbering patterns: season, episodes, range end.
    s: Option<String>,
    e: Option<String>,
    to: Option<String>,
}

impl Hit {
    fn season(&self) -> Option<u32> {
        self.s.as_deref()?.parse().ok()
    }
}

/// The matches of `r` in `t` that stand alone, as the *arr's lookarounds have them. A `to` group (an
/// `E01-03` range end) right before a digit or `p` (`-1080p`) is not part of the match.
fn standalone(r: &Regex, t: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut from = 0;
    while from <= t.len() {
        let Ok(Some(caps)) = r.captures_from_pos(t, from) else { break };
        let whole = caps.get(0).expect("whole match");
        let mut end = whole.end();
        let mut to_text = caps.name("to").map(|m| m.as_str().to_owned());
        if let Some(to) = caps.name("to")
            && t[to.end()..].chars().next().is_some_and(|c| c.is_ascii_digit() || c.eq_ignore_ascii_case(&'p'))
        {
            end = to.start() - 1;
            to_text = None;
        }
        let before = t[..whole.start()].chars().next_back();
        if !glued(before) && !glued(t[end..].chars().next()) {
            let group = |n: &str| caps.name(n).map(|m| m.as_str().to_owned());
            out.push(Hit { start: whole.start(), end, s: group("s"), e: group("e"), to: to_text });
            from = end.max(whole.start() + 1);
        } else {
            from = whole.start() + t[whole.start()..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// Every number from the first to the last, as Sonarr counts a list (`E01E03`) and a range alike.
fn through(first: u32, last: u32) -> Option<Vec<u32>> {
    (first <= last && last - first <= 50).then(|| (first..=last).collect())
}

/// The episodes a Sonarr title is for: one `SxxEyy` group (`E01E02`, `E01-E03`, `E01-03`), an anime
/// absolute number, or a bare `Sxx` season. Sonarr tries a hundred patterns in turn, so any other
/// number that one of them could take makes it not sure.
pub fn episodes(title: &str) -> Option<Episodes> {
    episodes_since(title, None)
}

/// [`episodes`] as `version` of Sonarr and every later one read them.
pub fn episodes_since(title: &str, version: Option<Version>) -> Option<Episodes> {
    let title = title::without_website(title::without_extension(title, MainKind::Sonarr));
    // Names Sonarr rewrites first, and H.266, whose number it takes for an episode.
    static ODD: LazyLock<Regex> = LazyLock::new(|| re(r"[【】]|(?:^|\D)266(?:\D|$)"));
    if title::unreadable(title).is_some() || is_match(&ODD, title) {
        return None;
    }
    // A group in brackets brings the anime patterns, unless it is taken for a codec.
    let anime = title.starts_with('[');
    if anime && is_match(&TECHNICAL, title.split(']').next().unwrap_or_default()) {
        return None;
    }
    let found = standalone(&SXXEYY, title);
    let seasons = standalone(&SEASON, title);
    match found.as_slice() {
        [h] => numbered(title, h, anime),
        [] => absolute(title, &seasons).or_else(|| season(title, seasons.as_slice(), anime, version)),
        _ => None,
    }
}

/// Whether one of `numberings` stands beside `h`.
fn beside(title: &str, h: &Hit, numberings: &[&Regex]) -> bool {
    let rest = format!("{} {}", &title[..h.start], &title[h.end..]);
    numberings.iter().any(|r| !standalone(r, &rest).is_empty())
}

/// What stands behind `h`, without the resolutions and codecs.
fn behind(title: &str, h: &Hit) -> String {
    TECHNICAL.replace_all(&title[h.end..], "").to_ascii_lowercase()
}

/// `S01E05` and its lists and ranges.
fn numbered(title: &str, h: &Hit, anime: bool) -> Option<Episodes> {
    // `S01E05_720` and `S01E05.x26` go on to a further episode, `S1E3.4K` to episode 4.
    static GOES_ON: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:[-_]|\W?[ex]){1,2}\d{2,3}(?:\D|$)"));
    static ONE_DIGIT: LazyLock<Regex> = LazyLock::new(|| re(r"^[\W_]?[ex]?\d{1,2}(?:\D|$)"));
    let joined = h.e.as_deref()?;
    let mut numbers: Vec<&str> = joined.split(['e', 'E']).skip(1).collect();
    numbers.iter_mut().for_each(|n| *n = n.trim_end_matches(['-', '_', '.', ' ']));
    let behind = behind(title, h);
    let any = |digits: usize| numbers.iter().any(|n| n.len() == digits);
    let long_season = h.s.as_ref().is_some_and(|s| s.len() > 2);
    let versioned = title[h.start..h.end].contains(['v', 'V']);
    let doubtful = beside(title, h, &[&OTHER_NUMBERING, &SEASON])
        || is_match(&GOES_ON, &behind)
        || (any(1) && (is_match(&ONE_DIGIT, &behind) || beside(title, h, &[&PART])))
        || ((any(4) || long_season) && title[..h.start].contains(|c: char| c.is_ascii_digit()))
        || (is_match(&CHECKSUM, title) && is_match(&LOOSE_NUMBER, &title[..h.start]))
        // Behind a group in brackets Sonarr wants two digits right after the season, and reads the
        // `06` of `S02E05-06` and a number that follows as absolute ones.
        || (anime
            && (h.to.is_some()
                || long_season
                || !joined.starts_with(['e', 'E'])
                || numbers.iter().any(|n| n.len() != 2)
                || behind.trim_start_matches(['-', '_', '.', ' ']).starts_with(|c: char| c.is_ascii_digit())
                || (versioned && (numbered_name(title, h.start) || is_match(&LOOSE_NUMBER, &behind)))));
    if doubtful {
        return None;
    }
    numbers.extend(h.to.as_deref());
    let numbers = through(numbers.first()?.parse().ok()?, numbers.last()?.parse().ok()?)?;
    Some(Episodes { season: h.season(), numbers, full_season: false, name_season: None })
}

/// Whether the name in front of `end` holds a number itself (`[Group] The 100 …`).
fn numbered_name(title: &str, end: usize) -> bool {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"\](?:.*\D)?\d{2,4}\D"));
    is_match(&NUMBER, &title[..end])
}

/// `[Group] Name - 12 (1080p)`: an absolute number. In `[Group] Name S2 - 05` the season is part of
/// the name, and the episode counts through.
fn absolute(title: &str, seasons: &[Hit]) -> Option<Episodes> {
    let c = ABSOLUTE.captures(title).ok().flatten()?;
    let (a, b) = (c.name("a")?, c.name("b"));
    let first = a.as_str().parse().ok()?;
    let last = b.map_or(Ok(first), |b| b.as_str().parse()).ok()?;
    let name = || numbered_name(title, a.start());
    // Four digits come last in Sonarr's order, so any shorter number goes first.
    let rest = TECHNICAL.replace_all(&title[a.end()..], "");
    let doubtful = (last > 99 && (name() || !seasons.is_empty()))
        || (b.is_some() && name())
        || (a.as_str().len() == 4 && (name() || is_match(&LOOSE_NUMBER, &rest)));
    let numbers = through(first, last).filter(|_| !doubtful)?;
    Some(Episodes { season: None, numbers, full_season: false, name_season: seasons.last().and_then(Hit::season) })
}

/// Since then a season behind a group, with something behind it, is read before any other number of an
/// anime's name.
const ANIME_SEASONS: Version = [4, 0, 9, 2244];

/// A bare `S03`: a season pack.
fn season(title: &str, seasons: &[Hit], anime: bool, version: Option<Version>) -> Option<Episodes> {
    // A number behind the season is an episode or a part in one of Sonarr's patterns, unless it is a
    // year, `4K` or `3D`; so is one between dashes, one in front of a bracket, any beside a checksum and
    // an `S2024E05` elsewhere.
    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| re(r"^[\W_]*(?:x|e|ep|p|part|vol|volume)?[\W_]*\d"));
    static NO_EPISODE: LazyLock<Regex> =
        LazyLock::new(|| re(r"^[-_. ](?:\d{4}[-_. ]+(?:[^-_. \[]|$)|(?:[48]k|3d)(?:[-_. ]|$))"));
    static ELSEWHERE: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i)S\d+[-_. ]?E\d|[-_. ]{3}\d{2}(?:\D|$)|\d{4}[-_. ]\[|^\d{6}[-_. ]"));
    let [h] = seasons else { return None };
    let behind = behind(title, h);
    let separator = |c: char| matches!(c, '-' | '_' | '.' | ' ');
    let anime_first = version.is_some_and(|v| v >= ANIME_SEASONS) && h.end < title.len();
    let doubtful = beside(title, h, &[&OTHER_NUMBERING, &SEASON, &PART])
        || !title[..h.start].ends_with(separator)
        || !(behind.is_empty() || behind.starts_with(separator))
        || (is_match(&NUMBERED, &behind) && (anime || !is_match(&NO_EPISODE, &behind)))
        || (anime && !anime_first && (numbered_name(title, h.start) || is_match(&LOOSE_NUMBER, &behind)))
        || is_match(&CHECKSUM, title)
        // `S03.Special.Edition` is a special to Sonarr, no season pack.
        || title.to_ascii_lowercase().contains("special")
        || is_match(&ELSEWHERE, title);
    (!doubtful).then(|| Episodes { season: h.season(), numbers: Vec::new(), full_season: true, name_season: None })
}

/// The patterns are fixed and without lookarounds, so an error cannot come of a title.
fn is_match(r: &Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}

/// Since then Radarr reads `Encore` and `Redux` as editions.
const MORE_EDITIONS: Version = [7, 1, 2, 11103];

/// `Parser.ParseEdition` on the simple title: `^.+?` and the edition pattern, so not at its start.
fn edition(title: &str, version: Option<Version>) -> Option<String> {
    let Some(simple) = title::simple_title(title) else {
        // Wherever the movie's name ends, there is none without one of the words.
        return (title::unreadable(title).is_none() && !title::has_edition_word(title)).then(String::new);
    };
    if !title::has_edition_word(&simple) {
        return Some(String::new());
    }
    let lower = simple.to_ascii_lowercase();
    if ["encore", "redux"].iter().any(|w| lower.contains(w)) && version.is_none_or(|v| v < MORE_EDITIONS) {
        return None;
    }
    let found = title::EDITION.captures_from_pos(&simple, 1).ok()?;
    Some(found.and_then(|c| c.name("edition").map(|m| m.as_str().replace('.', " "))).unwrap_or_default())
}

/// Radarr's year: the one in the title, else the movie's.
fn year(title: &str, media: Option<&MediaFacts>) -> Option<i32> {
    title::year(title)?.or_else(|| media?.year)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn flags_like_the_probe() {
        assert_eq!(flags(MainKind::Radarr, true, &attrs(&[("downloadvolumefactor", "0")])), 1);
        assert_eq!(flags(MainKind::Radarr, true, &attrs(&[("downloadvolumefactor", "0.25")])), 256);
        assert_eq!(flags(MainKind::Sonarr, true, &attrs(&[("downloadvolumefactor", "0.75")])), 64);
        assert_eq!(flags(MainKind::Sonarr, true, &attrs(&[("uploadvolumefactor", "2"), ("tag", "Internal")])), 4 | 8);
        assert_eq!(flags(MainKind::Radarr, false, &attrs(&[("downloadvolumefactor", "0")])), 0);
        assert_eq!(flags(MainKind::Radarr, true, &attrs(&[("downloadvolumefactor", "x")])), 0);
    }

    /// What Sonarr 4.0.0 to 4.0.20 answered: season, numbers, and release type (1 one episode, 2 more,
    /// 3 a season pack).
    #[test]
    fn episode_forms() {
        let e = |t| episodes(t).map(|e| (e.season, e.numbers.clone(), e.release_type()));
        for (title, season, numbers, release_type) in [
            ("Show.S01E01.1080p.WEB.h264-GRP", Some(1), vec![1], 1),
            ("Show.S01E01E02.1080p.WEB.h264-GRP", Some(1), vec![1, 2], 2),
            // A list counts through, as a range does.
            ("Show.S01E01E03.1080p.WEB.h264-GRP", Some(1), vec![1, 2, 3], 2),
            ("Show.S01E01-E03.1080p.WEB.h264-GRP", Some(1), vec![1, 2, 3], 2),
            ("Show.S01E01-03.1080p.WEB.h264-GRP", Some(1), vec![1, 2, 3], 2),
            ("Show.S01E05E05.1080p.WEB.h264-GRP", Some(1), vec![5], 1),
            ("Show.S01E05-1080p-GRP", Some(1), vec![5], 1),
            ("Show.S01E05v2.1080p.WEB.h264-GRP", Some(1), vec![5], 1),
            ("Show.S02.1080p.BluRay.x264-GRP", Some(2), vec![], 3),
            ("Show.S02.2019.1080p.BluRay.x264-GRP", Some(2), vec![], 3),
            ("The.100.S02.1080p.BluRay.x264-GRP", Some(2), vec![], 3),
            ("Show.S03.4K.HDR.x265-GRP", Some(3), vec![], 3),
            ("Show.S03.3D.1080p.BluRay.Half-SBS.x264-GRP", Some(3), vec![], 3),
            // Beside an episode a part is nothing.
            ("Show.S01E05.The.Return.Part.2.1080p.WEB.h264-GRP", Some(1), vec![5], 1),
            ("Show.S01E05.1080p.WEB.h264-GRP.part01.rar", Some(1), vec![5], 1),
            ("[SubsPlease] Frieren - 12 (1080p) [A1B2C3D4]", None, vec![12], 1),
            ("[SubsPlease] Frieren - 12-14 (1080p) [A1B2C3D4]", None, vec![12, 13, 14], 2),
            // The season is part of an anime's name; the episode is one, not a pack.
            ("[SubsPlease] Frieren S2 - 05 (1080p) [A1B2C3D4].mkv", None, vec![5], 1),
            ("[Erai-raws] Frieren - S2 - 05 [1080p][HEVC]", None, vec![5], 1),
            ("[Judas] Frieren S02 [BD 1080p x265]", Some(2), vec![], 3),
            ("[Judas] Frieren S02E05 [1080p][HEVC]", Some(2), vec![5], 1),
        ] {
            assert_eq!(e(title), Some((season, numbers, release_type)), "{title}");
        }
        let beside = |t| episodes(t).and_then(|e| e.named_season());
        assert_eq!(beside("[SubsPlease] Frieren S2 - 05 (1080p) [A1B2C3D4].mkv"), Some(2));
        assert_eq!(beside("[SubsPlease] Frieren - 05 (1080p) [A1B2C3D4].mkv"), None);
        for title in [
            "Show.2024.01.05.1080p",
            "Show.S01.Part.2.1080p",
            "Show.S01.Part.Two.1080p",
            "Show.1x05.720p",
            // A number behind the season or the episode is taken for one more by some pattern.
            "Show.S03.720.WEB.x264-GRP",
            "Show S03 - 05 1080p WEB",
            "Show_S01E05_720_WEB_x264-GRP",
            "Show.S1E3.4K.WEB.x265-GRP",
            "Show.S1E5.1080p.WEB.h264-GRP.part01.rar",
            "Show.S01E05.1080p.WEB.x266-GRP",
            // A special, whatever the season says.
            "Show.S03.Special.Edition.1080p.WEB",
            // The number of the name counts beside a checksum, or in older versions.
            "The 100 S02 (1080p) [ABCD1234]",
            "[Group] The 100 S02 (1080p)",
            "[Group] Show - S01 [1080p HEVC-10 AAC]",
            "[Group] Show S2 - 105 (1080p)",
            "[Group] Show S02E05-06 (1080p)",
            "[x264] Show - 05 (1080p)",
            "[Group] The 100 - 1005 (1080p)",
            "【Group】Show - 05 (1080p)",
        ] {
            assert_eq!(episodes(title), None, "{title}");
        }
    }

    /// The numbers in the name and the tags of an anime's season pack count for nothing since 4.0.9.
    #[test]
    fn a_newer_sonarr_reads_more_season_packs() {
        let read = |title, v| episodes_since(title, crate::filter::version(v)).map(|e| (e.season, e.full_season));
        for title in ["[Group] The 100 S02 (1080p)", "[Group] Show - S02 [English Dub] [1080p HEVC-10 AAC]"] {
            assert_eq!(read(title, "4.0.5.1710"), None, "{title}");
            assert_eq!(read(title, "4.0.9.2244"), Some((Some(2), true)), "{title}");
        }
        for title in ["[Group] Show S2 - 105 (1080p)", "[Group] The 100 S2"] {
            assert_eq!(read(title, "4.0.20.3014"), None, "{title}");
        }
    }

    /// Sonarr drops a language word that is the episode's title. Which episode an absolute number means
    /// is not known here, so every title of the series could be the one.
    #[test]
    fn the_languages_of_a_release_with_an_absolute_number() {
        let titles = |names: [&str; 3]| {
            let mut t = EpisodeTitles::default();
            (1..).zip(names).for_each(|(n, name)| t.insert(1, n, name.to_owned()));
            t.insert(0, 1, "Making the German Show".to_owned());
            t
        };
        let langs = |title: &str, titles: &EpisodeTitles| {
            let media = MediaFacts { title: "Show".into(), year: None, original: Some("Japanese") };
            let s = Source {
                kind: MainKind::Sonarr,
                version: None,
                title,
                attrs: &[],
                torrent: true,
                media: Some(&media),
                episode_titles: Some(titles),
                multi: Some(&[]),
            };
            let f = gather(&s, Needs { languages: true, ..Needs::default() });
            f.languages.ok_or_else(|| f.languages_unknown.unwrap())
        };
        use language::Unsure;
        let mut known = EpisodeTitles::default();
        known.insert(1, 1, "Pilot".to_owned());
        known.insert(1, 2, "The Storm".to_owned());
        known.insert(2, 1, "The French Doctor".to_owned());
        for title in [
            "[Grp] Show - 02 [1080p][German]",
            "[Grp] Show S2 - 02 [1080p][German]",
            "[Grp] Show - 01-03 [1080p][German]",
        ] {
            assert_eq!(langs(title, &known), Ok(vec!["German"]), "{title}");
        }
        assert_eq!(langs("[Grp] Show - 02 [1080p][French]", &known), Err(Unsure::EpisodeTitle));
        assert_eq!(langs("[Grp] Show - 02 [1080p]", &known), Ok(vec!["Japanese"]), "no language word, no doubt");
        // The scene has 1x02 as 2x01, and Sonarr's 2x01 as 3x01.
        let mut scene = known.clone();
        scene.renumber((1, 2), &[(2, 1)]);
        scene.renumber((2, 1), &[(3, 1)]);
        assert_eq!(langs("Show.S02E01.French.1080p.WEB.h264-GRP", &scene), Ok(vec!["French"]));
        assert_eq!(langs("Show.S03E01.German.1080p.WEB.h264-GRP", &scene), Ok(vec!["German"]));
        assert_eq!(langs("Show.S03E01.French.1080p.WEB.h264-GRP", &scene), Err(Unsure::EpisodeTitle));
        assert_eq!(langs("Show.S01E02.German.1080p.WEB.h264-GRP", &scene), Err(Unsure::EpisodeTitles));
        // The library does not have that many episodes: one more may be out, with any title.
        assert_eq!(langs("[Grp] Show - 04 [1080p][German]", &known), Err(Unsure::EpisodeTitles));
        // A special's title counts as well, though not for the number of episodes.
        assert_eq!(
            langs("[Grp] Show - 02 [1080p][German]", &titles(["Pilot", "The Storm", "Home"])),
            Err(Unsure::EpisodeTitle)
        );
        // A season and episode name one title.
        assert_eq!(
            langs("Show.S01E01.German.1080p.WEB.h264-GRP", &titles(["Pilot", "The Storm", "Home"])),
            Ok(vec!["German"])
        );
        assert_eq!(langs("Show.S01E09.German.1080p.WEB.h264-GRP", &known), Err(Unsure::EpisodeTitles));
        // One more title is seen at once.
        known.insert(2, 2, "The German Doctor".to_owned());
        assert_eq!(langs("[Grp] Show - 02 [1080p][German]", &known), Err(Unsure::EpisodeTitle));
    }

    #[test]
    fn editions_and_years() {
        let edition_in = |title, v| edition(title, crate::filter::version(v));
        let edition = |title| edition_in(title, "");
        assert_eq!(edition("The.Matrix.1999.Directors.Cut.1080p.BluRay.x264-GRP").as_deref(), Some("Directors Cut"));
        assert_eq!(edition("The.Matrix.1999.1080p.BluRay.x264-GRP").as_deref(), Some(""));
        assert_eq!(edition("The.Matrix.Directors.Cut.1999.1080p"), None, "it ends the name");
        // The name is gone before an edition is looked for.
        assert_eq!(edition("Final.Cut.of.a.Film.2022.1080p").as_deref(), Some(""));
        // Without one of the words it does not matter where the name ends.
        assert_eq!(edition("(Pack) The Matrix 1999 1080p BluRay").as_deref(), Some(""));
        assert_eq!(edition("(Pack) The Matrix 1999 Extended 1080p BluRay"), None);
        // An edition since Radarr 7.1.
        let redux = "Apocalypse.Now.1979.Redux.1080p.BluRay.x264-GRP";
        assert_eq!((edition(redux), edition_in(redux, "7.0.3.10918")), (None, None));
        assert_eq!(edition_in(redux, "7.1.2.11103").as_deref(), Some("Redux"));
        let m = MediaFacts { title: "X".into(), year: Some(2001), original: None };
        assert_eq!(year("The.Matrix.1999.1080p", Some(&m)), Some(1999));
        assert_eq!(year("Blade.Runner.2049.2017.1080p", Some(&m)), Some(2017));
        assert_eq!(year("Blade_Runner_2049_2017_1080p", Some(&m)), None);
        assert_eq!(year("Movie.1080p.BluRay", Some(&m)), Some(2001));
        assert_eq!(year("Movie.1080p.BluRay", None), None);
    }
}
