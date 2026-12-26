//! What a custom format reads of a release besides its title, quality, group and size
//! (docs/specs/release-filter.md §6.5–6.8): the languages the *arr will decide on, its indexer
//! flags, Sonarr's release type, Radarr's edition and year. Each is the *arr's value or `None`
//! when predatarr cannot be sure.

use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

use fancy_regex::Regex;

use super::formats::simple_title;
use super::language::{self, Lang, MediaFacts};
use super::quality::Parsed;
use crate::arr::ArrKind;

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
    /// By season and episode.
    titles: HashMap<(u32, u32), String>,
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

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The titles whose language words may be the release's, `None` when they are not all known.
    fn of(&self, e: &Episodes) -> Option<Vec<String>> {
        if let Some(season) = e.season {
            return e.numbers.iter().map(|n| self.titles.get(&(season, *n)).cloned()).collect();
        }
        let any = self.any.get_or_init(|| {
            let mut naming: Vec<String> =
                self.titles.values().filter(|t| language::names_one(ArrKind::Sonarr, t)).cloned().collect();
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
    pub kind: ArrKind,
    /// The title the *arr receives (after a rename).
    pub title: &'a str,
    pub parsed: &'a Parsed,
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
    let wants_episodes = s.kind == ArrKind::Sonarr && (needs.release_type || needs.languages);
    let episodes = wants_episodes.then(|| episodes(s.title)).flatten();
    let langs = needs.languages.then(|| languages(s, episodes.as_ref()));
    Facts {
        languages_unknown: langs.as_ref().and_then(|l| l.as_ref().err().copied()),
        languages: langs.and_then(Result::ok),
        original: s.media.and_then(|m| m.original),
        flags: Some(flags(s.kind, s.torrent, s.attrs)),
        release_type: episodes.as_ref().filter(|_| needs.release_type).map(Episodes::release_type),
        edition: (needs.edition && s.kind == ArrKind::Radarr).then(|| edition(s.title)).flatten(),
        year: (needs.year && s.kind == ArrKind::Radarr).then(|| year(s.title, s.media)).flatten(),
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
        title: s.title,
        group: s.parsed.group.as_deref(),
        indexer: &indexer,
        media: s.media,
        episode_titles: titles.as_deref(),
        multi: s.multi,
    })
}

/// `TorznabRssParser.GetFlags` on the attributes the proxy passes on. Newznab feeds give the *arr
/// no flags (spec §13 P8).
pub fn flags(kind: ArrKind, torrent: bool, attrs: &[(String, String)]) -> u32 {
    if !torrent {
        return 0;
    }
    let first = |name: &str| attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    let factor = |name: &str| first(name).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0);
    let tag = |t: &str| attrs.iter().any(|(k, v)| k.eq_ignore_ascii_case("tag") && v.eq_ignore_ascii_case(t));
    // (freeleech, halfleech, double upload, internal, scene, freeleech75, freeleech25)
    let bits: [u32; 7] = match kind {
        ArrKind::Radarr => [1, 2, 4, 32, 128, 256, 512],
        ArrKind::Sonarr => [1, 2, 4, 8, 16, 32, 64],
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
}

impl Episodes {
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
    LazyLock::new(|| re(r"(?i)S(?<s>\d{1,3})(?<e>(?:[-_. ]?E\d{1,4})+)(?:-(?<to>\d{1,4}))?"));
static SEASON: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)S(?<s>\d{1,3})"));
static ABSOLUTE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\[[^\]]+\][ _.]?[^\[\]]+? - (?<a>\d{1,4})(?:-(?<b>\d{1,4}))?(?:v\d)? [\[(]"));
static OTHER_NUMBERING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\d{1,2}x\d{2,3}|E\d{2,4}|Ep?\.? ?\d{1,4}|Part[ ._]?\d|Season|Saison|Staffel|Complete|(?:19|20)\d{2}[-_. ]\d{2}[-_. ]\d{2}",
    )
});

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

/// The episodes a Sonarr title is for: one `SxxEyy` group (`E01E02`, `E01-E03`, `E01-03`), a bare
/// `Sxx` season, or an anime absolute number. Anything else, or two of these, is not sure.
pub fn episodes(title: &str) -> Option<Episodes> {
    let found = standalone(&SXXEYY, title);
    if found.len() > 1 {
        return None;
    }
    let rest = |h: &Hit| format!("{} {}", &title[..h.start], &title[h.end..]);
    if let [h] = found.as_slice() {
        let season: u32 = h.s.as_deref()?.parse().ok()?;
        let joined = h.e.as_deref()?;
        let mut numbers: Vec<u32> = Vec::new();
        for part in joined.split(|ch: char| ch.eq_ignore_ascii_case(&'e')).skip(1) {
            numbers.push(part.trim_end_matches(['-', '_', '.', ' ']).parse().ok()?);
        }
        // `E01-E03` is a range in Sonarr, `E01E02` a list.
        if numbers.len() == 2 && joined.contains('-') {
            let (a, b) = (numbers[0], numbers[1]);
            if b <= a || b - a > 50 {
                return None;
            }
            numbers = (a..=b).collect();
        }
        if let Some(to) = &h.to {
            let to: u32 = to.parse().ok()?;
            let from = *numbers.last()?;
            if numbers.len() != 1 || to <= from || to - from > 50 {
                return None;
            }
            numbers = (from..=to).collect();
        }
        let rest = rest(h);
        if !standalone(&OTHER_NUMBERING, &rest).is_empty() || !standalone(&SEASON, &rest).is_empty() {
            return None;
        }
        return Some(Episodes { season: Some(season), numbers, full_season: false });
    }
    let seasons = standalone(&SEASON, title);
    if let [h] = seasons.as_slice() {
        let season: u32 = h.s.as_deref()?.parse().ok()?;
        if !standalone(&OTHER_NUMBERING, &rest(h)).is_empty() {
            return None;
        }
        return Some(Episodes { season: Some(season), numbers: Vec::new(), full_season: true });
    }
    if !seasons.is_empty() {
        return None;
    }
    let c = ABSOLUTE.captures(title).ok().flatten()?;
    let a: u32 = c.name("a")?.as_str().parse().ok()?;
    let numbers = match c.name("b") {
        Some(b) => {
            let b: u32 = b.as_str().parse().ok()?;
            if b <= a || b - a > 50 {
                return None;
            }
            (a..=b).collect()
        }
        None => vec![a],
    };
    Some(Episodes { season: None, numbers, full_season: false })
}

/// Radarr's `EditionRegex` (src/NzbDrone.Core/Parser/Parser.cs).
static EDITION: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)\(?\b(?<edition>(((Recut.|Extended.|Ultimate.)?(Director.?s|Collector.?s|Theatrical|Ultimate|Extended|Despecialized|",
        r"(Special|Rouge|Final|Assembly|Imperial|Diamond|Signature|Hunter|Rekall)(?=(.(Cut|Edition|Version)))|\d{2,3}(th)?.Anniversary)",
        r"(?:.(Cut|Edition|Version))?(.(Extended|Uncensored|Remastered|Unrated|Uncut|Open.?Matte|IMAX|Fan.?Edit))?|",
        r"((Uncensored|Remastered|Unrated|Uncut|Open?.Matte|IMAX|Fan.?Edit|Restored|((2|3|4)in1))))))\b\)?"
    ))
});

/// Every alternative of `EDITION` contains one of these.
const EDITION_WORDS: &[&str] = &[
    "director",
    "collector",
    "theatrical",
    "ultimate",
    "extended",
    "despecialized",
    "special",
    "rouge",
    "final",
    "assembly",
    "imperial",
    "diamond",
    "signature",
    "hunter",
    "rekall",
    "anniversary",
    "uncensored",
    "remastered",
    "unrated",
    "uncut",
    "matte",
    "imax",
    "fan",
    "restored",
    "in1",
];

/// `Parser.ParseEdition` (`^.+?` + the edition regex) on both readings of the title: the full one
/// and the simple one (where an edition before the year would have gone into the name).
fn edition(title: &str) -> Option<String> {
    let simple = simple_title(title)?;
    // The regex has a lookahead (fancy-regex's slow engine): run it only when a word it needs is there.
    let lower = title.to_ascii_lowercase();
    if !EDITION_WORDS.iter().any(|w| lower.contains(w)) {
        return Some(String::new());
    }
    let read = |t: &str| -> Option<String> {
        let mut from = 1;
        while from <= t.len() {
            match EDITION.captures_from_pos(t, from) {
                Ok(Some(c)) => {
                    let whole = c.get(0)?;
                    if whole.start() == 0 {
                        from = whole.end().max(1);
                        continue;
                    }
                    return Some(c.name("edition").map_or("", |m| m.as_str()).replace('.', " "));
                }
                Ok(None) => return Some(String::new()),
                Err(_) => return None,
            }
        }
        Some(String::new())
    };
    let (a, b) = (read(title)?, read(&simple)?);
    (a == b).then_some(a)
}

/// Radarr's year: the one in the title (exactly one plausible year), else the movie's.
fn year(title: &str, media: Option<&MediaFacts>) -> Option<i32> {
    let ys = super::formats::years(title);
    match ys.as_slice() {
        [] => media?.year,
        [(_, y)] => Some(*y),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn flags_like_the_probe() {
        assert_eq!(flags(ArrKind::Radarr, true, &attrs(&[("downloadvolumefactor", "0")])), 1);
        assert_eq!(flags(ArrKind::Radarr, true, &attrs(&[("downloadvolumefactor", "0.25")])), 256);
        assert_eq!(flags(ArrKind::Sonarr, true, &attrs(&[("downloadvolumefactor", "0.75")])), 64);
        assert_eq!(flags(ArrKind::Sonarr, true, &attrs(&[("uploadvolumefactor", "2"), ("tag", "Internal")])), 4 | 8);
        assert_eq!(flags(ArrKind::Radarr, false, &attrs(&[("downloadvolumefactor", "0")])), 0);
        assert_eq!(flags(ArrKind::Radarr, true, &attrs(&[("downloadvolumefactor", "x")])), 0);
    }

    #[test]
    fn episode_forms() {
        let e = |t| episodes(t).map(|e| (e.season, e.numbers.clone(), e.release_type()));
        assert_eq!(e("Show.S01E01.1080p.WEB.h264-GRP"), Some((Some(1), vec![1], 1)));
        assert_eq!(e("Show.S01E01E02.1080p"), Some((Some(1), vec![1, 2], 2)));
        assert_eq!(e("Show.S01E01-E03.1080p"), Some((Some(1), vec![1, 2, 3], 2)));
        assert_eq!(e("Show.S02.1080p.BluRay.x264-GRP"), Some((Some(2), vec![], 3)));
        assert_eq!(e("[SubsPlease] Frieren - 12 (1080p) [A1B2C3D4]"), Some((None, vec![12], 1)));
        assert_eq!(e("Show.2024.01.05.1080p"), None);
        assert_eq!(e("Show.S01.Part.2.1080p"), None);
        assert_eq!(e("Show.1x05.720p"), None);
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
            let parsed = Parsed::default();
            let s = Source {
                kind: ArrKind::Sonarr,
                title,
                parsed: &parsed,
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
        assert_eq!(edition("The.Matrix.1999.Directors.Cut.1080p.BluRay.x264-GRP").as_deref(), Some("Directors Cut"));
        assert_eq!(edition("The.Matrix.1999.1080p.BluRay.x264-GRP").as_deref(), Some(""));
        assert_eq!(edition("The.Matrix.Directors.Cut.1999.1080p").as_deref(), None);
        let m = MediaFacts { title: "X".into(), year: Some(2001), original: None };
        assert_eq!(year("The.Matrix.1999.1080p", Some(&m)), Some(1999));
        assert_eq!(year("Blade_Runner_2049_2017_1080p", Some(&m)), None);
        assert_eq!(year("Movie.1080p.BluRay", Some(&m)), Some(2001));
        assert_eq!(year("Movie.1080p.BluRay", None), None);
    }
}
