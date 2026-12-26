//! What an *arr refuses whatever the quality profile says (docs/specs/release-filter.md §4.4, §4.5): a
//! size outside the limits of the release's quality, and the words of its release profiles. Checked
//! against the answers of every supported version (§13 P17, P18).

use std::collections::HashMap;
use std::sync::OnceLock;

use super::facts::Episodes;
use super::pattern::Pattern;
use super::title;
use crate::arr::models::{ArrLimits, ReleaseProfile};
use crate::rules::Tri;

const MB: f64 = 1_048_576.0;
/// Most words compiled per instance; the rest are unknown.
const MAX_TERMS: usize = 2000;

/// The limits of one instance, compiled.
#[derive(Default)]
pub struct Limits {
    /// Bytes per minute by quality name, lower case. `None`: not read from the *arr yet.
    sizes: Option<HashMap<String, PerMinute>>,
    /// The largest release taken at all, in bytes.
    maximum: Option<u64>,
    profiles: Vec<Words>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PerMinute {
    min: Option<u64>,
    max: Option<u64>,
}

/// A release profile with its words.
struct Words {
    profile: ReleaseProfile,
    required: Vec<Term>,
    ignored: Vec<Term>,
}

enum Term {
    /// Text the title holds, in any case.
    Text(Cases),
    /// `/pattern/` or `/pattern/i`.
    Pattern(Pattern),
    /// Not evaluated: always unknown.
    Unsure,
}

/// A text in upper and in lower case.
struct Cases {
    upper: String,
    lower: String,
    /// As written; then one case says it all.
    ascii: bool,
}

impl Cases {
    fn of(s: &str) -> Self {
        if s.is_ascii() {
            return Self { upper: s.to_ascii_uppercase(), lower: s.to_ascii_lowercase(), ascii: true };
        }
        Self {
            upper: s.chars().map(|c| single(c.to_uppercase(), c)).collect(),
            lower: s.chars().map(|c| single(c.to_lowercase(), c)).collect(),
            ascii: false,
        }
    }
}

/// A release title made ready for many terms.
struct Title<'a> {
    text: &'a str,
    cases: Cases,
    /// Rust and .NET read some of its characters differently.
    unreadable: bool,
}

impl<'a> Title<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, cases: Cases::of(text), unreadable: title::unreadable(text).is_some() }
    }
}

/// How long the item of a release is.
#[derive(Clone, Copy)]
pub enum Length<'a> {
    /// A movie's minutes, when known.
    Movie(Option<u32>),
    Series(&'a Runtimes),
}

/// The minutes of a series' episodes.
#[derive(Debug, Clone, Default)]
pub struct Runtimes {
    by_episode: HashMap<(u32, u32), Option<u32>>,
    /// Releases may number the episodes in another way than the *arr.
    renumbered: bool,
    span: OnceLock<Option<(u32, u32)>>,
}

impl Runtimes {
    pub fn new(renumbered: bool) -> Self {
        Self { renumbered, ..Self::default() }
    }

    pub fn insert(&mut self, season: u32, episode: u32, minutes: Option<u32>) {
        self.by_episode.insert((season, episode), minutes);
        self.span.take();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The shortest and the longest episode, when all are known.
    fn span(&self) -> Option<(u32, u32)> {
        *self.span.get_or_init(|| {
            let all: Vec<u32> = self.by_episode.values().copied().collect::<Option<_>>()?;
            Some((*all.iter().min()?, *all.iter().max()?))
        })
    }

    /// The fewest and the most minutes a release of `e` can have: Sonarr adds up its episodes. Where the
    /// numbers may mean other episodes than the ones named, any of the series can be meant.
    fn of(&self, e: &Episodes) -> Option<(u32, u32)> {
        let same = |minutes: u32| (minutes, minutes);
        match (e.season, self.renumbered) {
            (Some(season), false) if e.full_season => {
                let mut minutes = self.by_episode.iter().filter(|((s, _), _)| *s == season).map(|(_, m)| *m).peekable();
                minutes.peek()?;
                minutes.sum::<Option<u32>>().map(same)
            }
            (Some(season), false) => {
                e.numbers.iter().map(|n| *self.by_episode.get(&(season, *n))?).sum::<Option<u32>>().map(same)
            }
            _ if e.numbers.is_empty() => None,
            _ => {
                let n = u32::try_from(e.numbers.len()).ok()?;
                self.span().map(|(shortest, longest)| (shortest * n, longest * n))
            }
        }
    }
}

/// Why a size could not be judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SizeDoubt {
    /// How long the movie or the episodes are is not known, or which episodes the release is for.
    Runtime,
    /// The *arr lists no size for the quality.
    Definition,
}

/// Why the words of a release profile could not be judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WordsDoubt {
    /// The profile is for one indexer, and which of the *arr's entries asked is not known.
    Indexer,
    /// A pattern predatarr cannot run, or a profile with settings it does not know.
    Term,
}

/// Whether the limits surely refuse a release (`Ok(true)`), do not (`Ok(false)`), or why that is not
/// known. The same for every quality profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub size: Result<bool, SizeDoubt>,
    pub words: Result<bool, WordsDoubt>,
}

impl Default for Bounds {
    fn default() -> Self {
        Self { size: Ok(false), words: Ok(false) }
    }
}

/// The sizes a release may have, for the explain view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeRange {
    /// The fewest and the most minutes the release can have.
    pub minutes: (u32, u32),
    /// Smaller is surely refused, in bytes.
    pub min: Option<u64>,
    /// Larger is surely refused, in bytes.
    pub max: Option<u64>,
}

/// One release profile's answer, for the explain view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordsAnswer<'a> {
    pub profile: &'a ReleaseProfile,
    /// Whether it is for this release's item and indexer.
    pub applies: Tri,
    /// Whether the title holds one of the required words; `None`: there are none.
    pub required: Option<Tri>,
    /// The ignored words the title surely holds.
    pub ignored: Vec<&'a str>,
    /// `Pass`: it surely refuses the release.
    pub refuses: Tri,
}

/// Which release a profile's words are asked about.
#[derive(Clone, Copy)]
pub struct Named<'a> {
    pub title: &'a str,
    /// The tags of its library item; `None` when no item is known.
    pub tags: Option<&'a [i64]>,
    /// The *arr's entries the request may have come through; empty when they are not known.
    pub entries: &'a [i64],
}

impl Limits {
    pub fn build(raw: &ArrLimits) -> Self {
        // Both round the limit to bytes per minute and multiply then (P17); C# rounds halves to even.
        let bytes = |mb: Option<f64>| mb.map(|n| (n * MB).round_ties_even() as u64).filter(|n| *n > 0);
        let mut budget = MAX_TERMS;
        let mut terms = |list: &[String]| -> Vec<Term> {
            list.iter()
                .map(|t| {
                    let left = budget > 0;
                    budget = budget.saturating_sub(1);
                    if left { Term::read(t) } else { Term::Unsure }
                })
                .collect()
        };
        Self {
            sizes: raw.sizes.as_ref().map(|list| {
                list.iter()
                    .map(|l| (l.quality.to_ascii_lowercase(), PerMinute { min: bytes(l.min), max: bytes(l.max) }))
                    .collect()
            }),
            maximum: raw.maximum_size.and_then(|n| u64::try_from(n).ok()?.checked_mul(1 << 20)).filter(|n| *n > 0),
            profiles: raw
                .release_profiles
                .iter()
                .flatten()
                .filter(|p| !(p.required.is_empty() && p.ignored.is_empty()))
                .map(|p| Words { required: terms(&p.required), ignored: terms(&p.ignored), profile: p.clone() })
                .collect(),
        }
    }

    /// Whether any quality has a limit, so that the runtime matters.
    pub fn sized(&self) -> bool {
        self.sizes.iter().flat_map(HashMap::values).any(|l| l.min.or(l.max).is_some())
    }

    /// The largest release the *arr takes at all, in bytes.
    pub fn maximum(&self) -> Option<u64> {
        self.maximum
    }

    /// The sizes the *arr takes for a release of `quality` of an item this long. `Ok(None)`: any.
    pub fn range(
        &self,
        quality: &str,
        length: Length<'_>,
        episodes: Option<&Episodes>,
    ) -> Result<Option<SizeRange>, SizeDoubt> {
        let Some(sizes) = &self.sizes else { return Ok(None) };
        let limit = sizes.get(&quality.to_ascii_lowercase()).ok_or(SizeDoubt::Definition)?;
        if limit.min.is_none() && limit.max.is_none() {
            return Ok(None);
        }
        let minutes = match length {
            Length::Movie(m) => m.map(|m| (m, m)),
            Length::Series(r) => episodes.and_then(|e| r.of(e)),
        };
        let minutes = minutes.ok_or(SizeDoubt::Runtime)?;
        Ok(Some(SizeRange {
            minutes,
            min: limit.min.map(|b| b.saturating_mul(minutes.0.into())),
            max: limit.max.map(|b| b.saturating_mul(minutes.1.into())),
        }))
    }

    /// Whether the *arr surely refuses `size`. Without a library item only its maximum for every release
    /// counts: the limits of a quality need a runtime. An unknown quality is the quality rule's doubt.
    pub fn size(
        &self,
        size: u64,
        quality: Option<&str>,
        item: Option<Length<'_>>,
        episodes: Option<&Episodes>,
    ) -> Result<bool, SizeDoubt> {
        // The *arr take a release that does not say its size.
        if size == 0 {
            return Ok(false);
        }
        if self.maximum.is_some_and(|m| size > m) {
            return Ok(true);
        }
        let Some((quality, length)) = quality.zip(item) else { return Ok(false) };
        let Some(range) = self.range(quality, length, episodes)? else { return Ok(false) };
        if range.min.is_some_and(|m| size < m) || range.max.is_some_and(|m| size > m) {
            return Ok(true);
        }
        // Of several runtimes one may refuse it.
        let (least, most) = (u64::from(range.minutes.0), u64::from(range.minutes.1));
        let sure =
            range.min.is_none_or(|m| size >= m / least * most) && range.max.is_none_or(|m| size <= m / most * least);
        if sure { Ok(false) } else { Err(SizeDoubt::Runtime) }
    }

    /// Whether a release profile surely refuses the release.
    pub fn words(&self, r: Named<'_>) -> Result<bool, WordsDoubt> {
        let mut doubt = None;
        if self.profiles.is_empty() {
            return Ok(false);
        }
        let title = Title::new(r.title);
        for w in &self.profiles {
            let applies = w.applies(r);
            if applies == Tri::Fail {
                continue;
            }
            match applies.and(w.refuses(&title)) {
                Tri::Pass => return Ok(true),
                Tri::Fail => {}
                Tri::Unknown if applies == Tri::Unknown => doubt = Some(WordsDoubt::Indexer),
                Tri::Unknown => doubt = Some(WordsDoubt::Term),
            }
        }
        doubt.map_or(Ok(false), Err)
    }

    /// What each release profile says about the release, those for other items or indexers left out.
    pub fn explain_words(&self, r: Named<'_>) -> Vec<WordsAnswer<'_>> {
        let title = Title::new(r.title);
        self.profiles
            .iter()
            .map(|w| {
                let applies = w.applies(r);
                let ignored = w.ignored.iter().zip(&w.profile.ignored);
                WordsAnswer {
                    profile: &w.profile,
                    applies,
                    required: (!w.required.is_empty()).then(|| holds(&w.required, &title)),
                    ignored: ignored.filter(|(t, _)| t.held(&title) == Tri::Pass).map(|(_, s)| s.as_str()).collect(),
                    refuses: applies.and(w.refuses(&title)),
                }
            })
            .filter(|a| a.applies != Tri::Fail)
            .collect()
    }
}

/// Whether `title` holds one of `terms`.
fn holds(terms: &[Term], title: &Title<'_>) -> Tri {
    terms.iter().fold(Tri::Fail, |any, t| if any == Tri::Pass { any } else { any.or(t.held(title)) })
}

impl Words {
    /// Whether the profile is for the release: for its item by the tags, and for the entry that asked. A
    /// profile with tags is for no release without a library item.
    fn applies(&self, r: Named<'_>) -> Tri {
        let p = &self.profile;
        if !p.tags.is_empty() && !r.tags.is_some_and(|of| of.iter().any(|t| p.tags.contains(t))) {
            return Tri::Fail;
        }
        match r.entries {
            _ if p.indexer_id == 0 => Tri::Pass,
            [] => Tri::Unknown,
            entries if entries.iter().all(|e| *e == p.indexer_id) => Tri::Pass,
            entries if entries.contains(&p.indexer_id) => Tri::Unknown,
            _ => Tri::Fail,
        }
    }

    /// Whether the words refuse `title`: none of the required ones, or one of the ignored.
    fn refuses(&self, title: &Title<'_>) -> Tri {
        let missing = match holds(&self.required, title) {
            _ if self.required.is_empty() => Tri::Fail,
            Tri::Pass => Tri::Fail,
            Tri::Fail => Tri::Pass,
            Tri::Unknown => Tri::Unknown,
        };
        let refuses = missing.or(holds(&self.ignored, title));
        // A setting predatarr does not know may switch the profile off for this release.
        if self.profile.unfamiliar && refuses == Tri::Pass { Tri::Unknown } else { refuses }
    }
}

impl Term {
    /// `/pattern/` with the modifiers `i`, `m` and `s` is a regular expression, in this case as written
    /// without `i`; anything else without two slashes is text (P18). What the *arr make of a pattern with
    /// text around it, or refuse to run, is not sure.
    fn read(term: &str) -> Self {
        if term.matches('/').count() < 2 {
            return if term.trim().is_empty() { Self::Unsure } else { Self::Text(Cases::of(term)) };
        }
        let regex = || {
            let (pattern, modifiers) = term.trim().strip_prefix('/')?.rsplit_once('/')?;
            let known = !pattern.is_empty() && modifiers.chars().all(|c| matches!(c, 'i' | 'm' | 's'));
            let once: String = "ims".chars().filter(|c| modifiers.contains(*c)).collect();
            known.then(|| Pattern::compile_with(pattern, &once))?
        };
        regex().map_or(Self::Unsure, Self::Pattern)
    }

    fn held(&self, title: &Title<'_>) -> Tri {
        match self {
            Self::Unsure => Tri::Unknown,
            Self::Pattern(_) if title.unreadable => Tri::Unknown,
            Self::Pattern(p) => p.matches(title.text),
            // .NET compares letter by letter in upper case; where that and lower case differ (`ı`, `ſ`)
            // the answer is not sure.
            Self::Text(t) if t.ascii && title.cases.ascii => {
                if title.cases.lower.contains(&t.lower) {
                    Tri::Pass
                } else {
                    Tri::Fail
                }
            }
            Self::Text(t) => match (title.cases.upper.contains(&t.upper), title.cases.lower.contains(&t.lower)) {
                (true, true) => Tri::Pass,
                (false, false) => Tri::Fail,
                _ => Tri::Unknown,
            },
        }
    }
}

/// Whether a name may be a special's to Sonarr, whose size it does not check for some (`- 01 OVA`, but
/// not `S01E01.OVA`, P17).
pub fn names_a_special(title: &str) -> bool {
    title.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| {
        let word = word.trim_end_matches(|c: char| c.is_ascii_digit()).to_ascii_lowercase();
        matches!(word.as_str(), "special" | "specials" | "sp" | "ova" | "ovas" | "ovd" | "oav" | "oad")
    })
}

/// The other case of `c` when that is one letter, as in .NET (`ß` and `İ` stay as they are).
fn single(mut other: impl Iterator<Item = char>, c: char) -> char {
    match (other.next(), other.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arr::models::SizeLimit;
    use crate::filter::facts::episodes;

    fn limits(sizes: &[(&str, Option<f64>, Option<f64>)], profiles: Vec<ReleaseProfile>) -> Limits {
        let sizes =
            sizes.iter().map(|(q, min, max)| SizeLimit { quality: (*q).into(), min: *min, max: *max }).collect();
        Limits::build(&ArrLimits { sizes: Some(sizes), maximum_size: None, release_profiles: Some(profiles) })
    }

    fn series(renumbered: bool, minutes: &[(u32, u32, Option<u32>)]) -> Runtimes {
        let mut r = Runtimes::new(renumbered);
        minutes.iter().for_each(|(s, e, m)| r.insert(*s, *e, *m));
        r
    }

    #[test]
    fn a_size_counts_per_minute_of_the_movie() {
        let l = limits(&[("Bluray-1080p", Some(10.0), Some(50.0)), ("SDTV", None, Some(0.0))], vec![]);
        let ask = |mb: u64, quality, minutes| l.size(mb << 20, Some(quality), Some(Length::Movie(minutes)), None);
        assert_eq!(ask(999, "Bluray-1080p", Some(100)), Ok(true));
        assert_eq!(ask(1000, "Bluray-1080p", Some(100)), Ok(false));
        assert_eq!(ask(5000, "Bluray-1080p", Some(100)), Ok(false));
        assert_eq!(ask(5001, "Bluray-1080p", Some(100)), Ok(true));
        assert_eq!(ask(0, "Bluray-1080p", Some(100)), Ok(false), "a release that does not say its size is taken");
        assert_eq!(ask(1, "Bluray-1080p", None), Err(SizeDoubt::Runtime));
        assert_eq!(ask(1, "SDTV", None), Ok(false), "no limit needs no runtime");
        assert_eq!(ask(1, "CAM", Some(100)), Err(SizeDoubt::Definition));
        // Neither a quality nor an item: not judged by this rule.
        assert_eq!(l.size(1, None, Some(Length::Movie(Some(100))), None), Ok(false));
        assert_eq!(l.size(1, Some("Bluray-1080p"), None, None), Ok(false));
        // Not read from the *arr: nothing to judge with.
        assert_eq!(Limits::default().size(1, Some("CAM"), Some(Length::Movie(None)), None), Ok(false));
    }

    #[test]
    fn the_maximum_of_the_arr_needs_no_item() {
        let l = Limits::build(&ArrLimits { maximum_size: Some(1500), ..ArrLimits::default() });
        assert_eq!(l.size(1500 << 20, None, None, None), Ok(false));
        assert_eq!(l.size((1500 << 20) + 1, None, None, None), Ok(true));
        let none = Limits::build(&ArrLimits { maximum_size: Some(0), ..ArrLimits::default() });
        assert_eq!(none.size(u64::MAX, None, None, None), Ok(false));
    }

    #[test]
    fn episodes_add_up_and_doubtful_ones_leave_room() {
        let own = series(false, &[(0, 1, Some(5)), (1, 1, Some(60)), (1, 2, Some(40)), (2, 1, Some(40)), (2, 2, None)]);
        let of = |r: &Runtimes, title: &str| r.of(&episodes(title).unwrap());
        assert_eq!(of(&own, "Show.S01E01.1080p.WEB-DL-GRP"), Some((60, 60)));
        assert_eq!(of(&own, "Show.S01E01E02.1080p.WEB-DL-GRP"), Some((100, 100)));
        assert_eq!(of(&own, "Show.S01.1080p.WEB-DL-GRP"), Some((100, 100)));
        assert_eq!(of(&own, "Show.S02.1080p.WEB-DL-GRP"), None, "an episode of unknown length");
        assert_eq!(of(&own, "Show.S01E03.1080p.WEB-DL-GRP"), None, "not in the library");
        assert_eq!(of(&own, "Show.S03.1080p.WEB-DL-GRP"), None, "nor this season");
        // Another numbering: any episode, and a season is not known.
        let other = series(true, &[(1, 1, Some(60)), (1, 2, Some(40))]);
        assert_eq!(of(&other, "Show.S01E01.1080p.WEB-DL-GRP"), Some((40, 60)));
        assert_eq!(of(&other, "[Group] Show - 01-02 (1080p)"), Some((80, 120)));
        assert_eq!(of(&other, "Show.S01.1080p.WEB-DL-GRP"), None);
        // Between the shortest's and the longest's limit it is not sure.
        let l = limits(&[("WEBDL-1080p", Some(10.0), Some(50.0))], vec![]);
        let e = episodes("Show.S01E01.1080p.WEB-DL-GRP");
        let ask = |mb: u64| l.size(mb << 20, Some("WEBDL-1080p"), Some(Length::Series(&other)), e.as_ref());
        assert_eq!(
            [ask(399), ask(400), ask(600), ask(2000), ask(2001), ask(3001)],
            [Ok(true), Err(SizeDoubt::Runtime), Ok(false), Ok(false), Err(SizeDoubt::Runtime), Ok(true)]
        );
    }

    fn profile(required: &[&str], ignored: &[&str]) -> ReleaseProfile {
        let own = |l: &[&str]| l.iter().map(|t| (*t).to_owned()).collect();
        ReleaseProfile { id: 1, required: own(required), ignored: own(ignored), ..ReleaseProfile::default() }
    }

    fn named(title: &str) -> Named<'_> {
        Named { title, tags: None, entries: &[] }
    }

    #[test]
    fn required_and_ignored_words() {
        let ask = |p: ReleaseProfile, title: &str| limits(&[], vec![p]).words(named(title));
        let title = "Movie.2020.German.DL.1080p.WEB-DL.x264-GRP";
        assert_eq!(ask(profile(&["french", "GERMAN"], &[]), title), Ok(false), "one of them is enough");
        assert_eq!(ask(profile(&["french", "italian"], &[]), title), Ok(true));
        assert_eq!(ask(profile(&[], &["french", "x264"]), title), Ok(true));
        assert_eq!(ask(profile(&["german"], &["x264"]), title), Ok(true));
        assert_eq!(ask(profile(&["/german/"], &[]), title), Ok(true), "a pattern minds the case");
        assert_eq!(ask(profile(&["/german/i"], &[]), title), Ok(false));
        assert_eq!(ask(profile(&["fılm"], &[]), "FILM.2020"), Err(WordsDoubt::Term), "one letter in one case only");
        // One that does not run leaves it open, unless another word settles it.
        assert_eq!(ask(profile(&["/ger(man/i"], &[]), title), Err(WordsDoubt::Term));
        assert_eq!(ask(profile(&["/ger(man/i", "german"], &[]), title), Ok(false));
        assert_eq!(ask(profile(&[], &["/ger(man/i", "german"]), title), Ok(true));
        let new = ReleaseProfile { unfamiliar: true, ..profile(&["french"], &[]) };
        assert_eq!(ask(new, title), Err(WordsDoubt::Term));
    }

    #[test]
    fn a_profile_is_for_its_tags_and_its_indexer() {
        let ask = |tags: &[i64], indexer_id, of: Option<&[i64]>, entries: &[i64]| {
            let p = ReleaseProfile { tags: tags.to_vec(), indexer_id, ..profile(&["never"], &[]) };
            limits(&[], vec![p]).words(Named { title: "Movie.2020-GRP", tags: of, entries })
        };
        assert_eq!(ask(&[1, 2], 0, Some(&[2]), &[]), Ok(true));
        assert_eq!(ask(&[1], 0, Some(&[2]), &[]), Ok(false));
        assert_eq!(ask(&[1], 0, None, &[]), Ok(false), "no item, so no tags");
        assert_eq!(ask(&[], 7, None, &[7]), Ok(true));
        assert_eq!(ask(&[], 7, None, &[8]), Ok(false));
        assert_eq!(ask(&[], 7, None, &[7, 8]), Err(WordsDoubt::Indexer));
        assert_eq!(ask(&[], 7, None, &[]), Err(WordsDoubt::Indexer));
    }
}
