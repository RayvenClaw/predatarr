//! Custom formats evaluated the *arr's way, with three values (docs/specs/release-filter.md §6):
//! a format predatarr cannot evaluate with certainty is `Unknown`, never guessed.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::arr::ArrKind;
use crate::arr::models::{CustomFormat, QualityProfile, Specification};
use crate::rules::Tri;

use super::facts::{self, Facts, Needs, Source};
use super::language::{self, Lang, MediaFacts, ORIGINAL, UNKNOWN};
pub use super::pattern::{MAX_PATTERN, Pattern};
use super::quality::Parsed;

/// Most specifications compiled per instance; the rest are unknown.
pub const MAX_SPECS: usize = 2000;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// Sizes this close to a size limit are unknown (rounding in the *arr is not ours).
const SIZE_SLACK: f64 = 1024.0 * 1024.0;
/// Each format with its match, in the order of the instance's formats.
pub type Matches = Arc<[(i64, Tri)]>;
/// Titles whose results are remembered per instance; the memo is emptied when full.
const MEMO_MAX: usize = 20_000;

enum Check {
    Title(Pattern),
    Group(Pattern),
    Source(i64),
    Resolution(i64),
    Modifier(i64),
    Size {
        min: f64,
        max: f64,
    },
    /// The release's languages contain `lang` (or, `except`, one other than it). `Original` is
    /// the item's original language.
    Language {
        lang: Lang,
        except: bool,
    },
    /// The indexer flag bits are all set.
    Flag(u32),
    /// Sonarr's release type.
    ReleaseType(i64),
    /// Radarr's parsed edition matches.
    Edition(Pattern),
    /// Radarr's year is in `min..=max`.
    Year {
        min: i64,
        max: i64,
    },
    /// Not evaluated: always unknown. Holds the implementation name for the report and why.
    Unsupported(String, &'static str),
}

struct Spec {
    required: bool,
    negate: bool,
    check: Check,
    /// `Implementation 'name'`, for the diagnostics.
    label: String,
}

/// One custom format: its specifications grouped by implementation, as the *arr groups them.
struct Format {
    id: i64,
    groups: Vec<Vec<Spec>>,
}

/// What a release brings to the judgement besides its title.
pub struct Release<'a> {
    pub title: &'a str,
    pub size: u64,
    pub parsed: &'a Parsed,
    pub facts: &'a Facts,
}

/// At most this many words are tried as a group.
const GROUP_WINDOWS_MAX: usize = 120;

/// Every text the *arr could have read as the release group of a title without a bracket: a word
/// (letters and digits) or two words joined by one dash, from any word of the title. `None` for a
/// title with a bracket (an anime group is read in more ways) or with a character outside ASCII,
/// and for one with more words than are worth trying.
fn group_windows(title: &str) -> Option<Vec<&str>> {
    if !title.is_ascii() || title.contains(['[', ']']) {
        return None;
    }
    let b = title.as_bytes();
    let word_end = |from: usize| from + b[from..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let end = word_end(i);
        out.push(&title[i..end]);
        if b.get(end) == Some(&b'-') && b.get(end + 1).is_some_and(u8::is_ascii_alphanumeric) {
            out.push(&title[i..word_end(end + 1)]);
        }
        if out.len() > GROUP_WINDOWS_MAX {
            return None;
        }
        i = end;
    }
    Some(out)
}

/// The custom formats of one instance, compiled.
pub struct Formats {
    kind: ArrKind,
    formats: Vec<Format>,
    /// Specifications that are always unknown, by implementation (for the report).
    pub unsupported: Vec<(String, usize)>,
    /// Names of formats with a pattern that did not compile.
    pub broken: Vec<String>,
    blown: AtomicU64,
    memo: Mutex<HashMap<(String, u64, Facts), Matches>>,
    /// The unknown conditions of each unknown format, for the diagnostics; remembered like `memo`.
    doubts_memo: Mutex<HashMap<(String, u64, Facts), Doubts>>,
    /// The release facts the conditions read.
    pub needs: Needs,
    facts_memo: Mutex<HashMap<FactsKey, Facts>>,
}

/// Everything the facts of a release depend on.
#[derive(PartialEq, Eq, Hash)]
struct FactsKey {
    title: String,
    torrent: bool,
    attrs: Vec<(String, String)>,
    media: Option<MediaFacts>,
    episode_titles: Option<Vec<String>>,
    multi: Option<Vec<Lang>>,
}

fn field<'a>(s: &'a Specification, name: &str) -> Option<&'a serde_json::Value> {
    s.fields.iter().find(|f| f.name == name).map(|f| &f.value)
}

impl Formats {
    pub fn build(kind: ArrKind, formats: &[CustomFormat]) -> Self {
        let mut out = Self {
            kind,
            formats: Vec::new(),
            unsupported: Vec::new(),
            broken: Vec::new(),
            blown: AtomicU64::new(0),
            memo: Mutex::default(),
            doubts_memo: Mutex::default(),
            needs: Needs::default(),
            facts_memo: Mutex::default(),
        };
        let mut budget = MAX_SPECS;
        for cf in formats {
            let mut groups: Vec<(String, Vec<Spec>)> = Vec::new();
            let mut broken = false;
            for s in &cf.specifications {
                let check = if budget == 0 {
                    Check::Unsupported(s.implementation.clone(), "over_spec_budget")
                } else {
                    budget -= 1;
                    let pattern = || field(s, "value").and_then(|v| v.as_str()).and_then(Pattern::compile);
                    let int = || field(s, "value").and_then(serde_json::Value::as_i64);
                    let bounds = |lo: &str, hi: &str| {
                        field(s, lo)
                            .and_then(serde_json::Value::as_f64)
                            .zip(field(s, hi).and_then(serde_json::Value::as_f64))
                    };
                    let radarr = kind == ArrKind::Radarr;
                    let compiled = match s.implementation.as_str() {
                        "ReleaseTitleSpecification" => pattern().map(Check::Title),
                        "ReleaseGroupSpecification" => pattern().map(Check::Group),
                        "SourceSpecification" => int().map(Check::Source),
                        "ResolutionSpecification" => int().map(Check::Resolution),
                        "QualityModifierSpecification" if radarr => int().map(Check::Modifier),
                        "SizeSpecification" => match bounds("min", "max") {
                            Some((min, max)) if min >= 0.0 && max >= min => Some(Check::Size { min, max }),
                            _ => None,
                        },
                        // A language id this version does not know stays unknown.
                        "LanguageSpecification" => int().map(|id| match language::by_id(kind, id) {
                            Some(lang) => Check::Language {
                                lang,
                                except: field(s, "exceptLanguage")
                                    .and_then(serde_json::Value::as_bool)
                                    .unwrap_or(false),
                            },
                            None => Check::Unsupported(s.implementation.clone(), "unknown_language_id"),
                        }),
                        "IndexerFlagSpecification" => int().and_then(|v| u32::try_from(v).ok()).map(Check::Flag),
                        "ReleaseTypeSpecification" if !radarr => {
                            int().filter(|v| (0..=3).contains(v)).map(Check::ReleaseType)
                        }
                        "EditionSpecification" if radarr => pattern().map(Check::Edition),
                        "YearSpecification" if radarr => match bounds("min", "max") {
                            Some((min, max)) if min.fract() == 0.0 && max.fract() == 0.0 => {
                                Some(Check::Year { min: min as i64, max: max as i64 })
                            }
                            _ => None,
                        },
                        _ => Some(Check::Unsupported(s.implementation.clone(), "not_supported")),
                    };
                    compiled.unwrap_or_else(|| {
                        broken = true;
                        Check::Unsupported(s.implementation.clone(), "invalid")
                    })
                };
                match &check {
                    Check::Language { .. } => out.needs.languages = true,
                    Check::ReleaseType(_) => out.needs.release_type = true,
                    Check::Edition(_) => out.needs.edition = true,
                    Check::Year { .. } => out.needs.year = true,
                    _ => {}
                }
                if let Check::Unsupported(name, _) = &check {
                    match out.unsupported.iter_mut().find(|(n, _)| n == name) {
                        Some((_, c)) => *c += 1,
                        None => out.unsupported.push((name.clone(), 1)),
                    }
                }
                let label = format!("{} '{}'", s.implementation, s.name);
                let spec = Spec { required: s.required, negate: s.negate, check, label };
                match groups.iter_mut().find(|(impl_, _)| *impl_ == s.implementation) {
                    Some((_, g)) => g.push(spec),
                    None => groups.push((s.implementation.clone(), vec![spec])),
                }
            }
            if broken {
                out.broken.push(cf.name.clone());
            }
            out.formats.push(Format { id: cf.id, groups: groups.into_iter().map(|(_, g)| g).collect() });
        }
        out
    }

    pub fn len(&self) -> usize {
        self.formats.len()
    }

    pub fn is_empty(&self) -> bool {
        self.formats.is_empty()
    }

    /// How many patterns were disabled after running into the backtracking limit.
    pub fn blown(&self) -> u64 {
        self.blown.load(Ordering::Relaxed)
    }

    fn pattern(&self, p: &Pattern, hay: &str) -> Tri {
        let was = p.blown();
        let r = p.matches(hay);
        if !was && p.blown() {
            self.blown.fetch_add(1, Ordering::Relaxed);
        }
        r
    }

    /// A group the parser would not name, judged by every group the *arr could have read: the *arr's
    /// group is `None` or one or two words of the title joined by a dash (spec §5.4, checked on every
    /// title of the corpus), and a pattern none of those matches fails for sure, as a missing group
    /// does. `None` where the reading does not apply (a bracket, which the *arr read in more ways,
    /// or text outside ASCII).
    fn group_by_windows(&self, p: &Pattern, title: &str) -> Option<Tri> {
        let words = group_windows(title)?;
        let mut all = Tri::Fail;
        for w in words {
            all = all.or(self.pattern(p, w));
            if all != Tri::Fail {
                break;
            }
        }
        // A pattern that matches a possible group does not make the release match: the *arr may have
        // read none.
        Some(if all == Tri::Fail { Tri::Fail } else { Tri::Unknown })
    }

    fn spec(&self, s: &Spec, r: &Release<'_>, simple: Option<&str>) -> Tri {
        let q = r.parsed.quality;
        let raw = match &s.check {
            Check::Unsupported(..) => Tri::Unknown,
            Check::Title(p) => match self.kind {
                ArrKind::Sonarr => self.pattern(p, r.title),
                // Radarr matches the title with the movie name replaced (spec §13 P5): sure only
                // when that makes no difference.
                ArrKind::Radarr => match simple {
                    None => Tri::Unknown,
                    Some(simple) => {
                        let (a, b) = (self.pattern(p, r.title), self.pattern(p, simple));
                        if a == b { a } else { Tri::Unknown }
                    }
                },
            },
            Check::Group(p) => match &r.parsed.group {
                Some(g) => self.pattern(p, g),
                None => self.group_by_windows(p, r.title).unwrap_or(Tri::Unknown),
            },
            Check::Source(v) => q.map_or(Tri::Unknown, |q| tri(q.source_value(self.kind) == *v)),
            Check::Resolution(v) => q.map_or(Tri::Unknown, |q| tri(i64::from(q.resolution) == *v)),
            Check::Modifier(v) => q.map_or(Tri::Unknown, |q| tri(q.modifier_value() == *v)),
            Check::Size { min, max } => {
                let size = r.size as f64;
                let (lo, hi) = (min * GIB, max * GIB);
                if r.size == 0 || (size - lo).abs() < SIZE_SLACK || (size - hi).abs() < SIZE_SLACK {
                    Tri::Unknown
                } else {
                    tri(size > lo && size <= hi)
                }
            }
            Check::Language { lang, except } => {
                let f = r.facts;
                // `Original` compares with the item's original language, unless that is unknown.
                let compared = match (*lang, f.original) {
                    (ORIGINAL, Some(o)) if o != UNKNOWN => o,
                    (ORIGINAL, None) => return Tri::Unknown,
                    (l, _) => l,
                };
                match &f.languages {
                    None => Tri::Unknown,
                    Some(langs) if *except => tri(langs.iter().any(|l| *l != compared)),
                    Some(langs) => tri(langs.contains(&compared)),
                }
            }
            Check::Flag(bits) => r.facts.flags.map_or(Tri::Unknown, |f| tri(f & bits == *bits)),
            Check::ReleaseType(v) => r.facts.release_type.map_or(Tri::Unknown, |t| tri(t == *v)),
            Check::Edition(p) => r.facts.edition.as_deref().map_or(Tri::Unknown, |e| self.pattern(p, e)),
            Check::Year { min, max } => {
                r.facts.year.map_or(Tri::Unknown, |y| tri((*min..=*max).contains(&i64::from(y))))
            }
        };
        if s.negate { not(raw) } else { raw }
    }

    /// Every format with its match: `Pass`, `Fail` or `Unknown`. Remembered per title, size and facts:
    /// RSS polls and cache hits bring the same releases again and again.
    pub fn evaluate(&self, r: &Release<'_>) -> Matches {
        let key = (r.title.to_owned(), r.size, r.facts.clone());
        if let Some(hit) = self.memo.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return hit.clone();
        }
        let simple = (self.kind == ArrKind::Radarr).then(|| simple_title(r.title)).flatten();
        let out: Matches = self.formats.iter().map(|f| (f.id, self.format(f, r, simple.as_deref()))).collect();
        let mut memo = self.memo.lock().unwrap_or_else(|e| e.into_inner());
        if memo.len() >= MEMO_MAX {
            memo.clear();
        }
        memo.insert(key, out.clone());
        out
    }

    /// The facts of a release (spec §6.5) that these conditions read, remembered like the matches.
    pub fn facts(&self, s: &Source<'_>) -> Facts {
        let relevant = |k: &str| {
            ["language", "downloadvolumefactor", "uploadvolumefactor", "tag"].iter().any(|n| k.eq_ignore_ascii_case(n))
        };
        let episodes = (self.needs.languages && s.kind == ArrKind::Sonarr && s.episode_titles.is_some())
            .then(|| facts::episodes(s.title))
            .flatten();
        let key = FactsKey {
            title: s.title.to_owned(),
            torrent: s.torrent,
            attrs: s.attrs.iter().filter(|(k, _)| relevant(k)).cloned().collect(),
            media: s.media.cloned(),
            episode_titles: facts::episode_titles(s, episodes.as_ref()),
            multi: s.multi.map(<[Lang]>::to_vec),
        };
        if let Some(hit) = self.facts_memo.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return hit.clone();
        }
        let out = facts::gather(s, self.needs);
        let mut memo = self.facts_memo.lock().unwrap_or_else(|e| e.into_inner());
        if memo.len() >= MEMO_MAX {
            memo.clear();
        }
        memo.insert(key, out.clone());
        out
    }

    fn format(&self, f: &Format, r: &Release<'_>, simple: Option<&str>) -> Tri {
        let mut all = Tri::Pass;
        for g in &f.groups {
            // A group matches when no required spec fails and at least one spec passes. Required
            // specs go first, so a failing one ends the group early.
            let mut required = Tri::Pass;
            for s in g.iter().filter(|s| s.required) {
                required = required.and(self.spec(s, r, simple));
                if required == Tri::Fail {
                    return Tri::Fail;
                }
            }
            let mut any = Tri::Fail;
            for s in g {
                any = any.or(self.spec(s, r, simple));
                if any == Tri::Pass {
                    break;
                }
            }
            all = all.and(required.and(any));
            if all == Tri::Fail {
                return Tri::Fail;
            }
        }
        all
    }
}

/// The conditions that answered unknown, with why, for each format whose answer was unknown.
pub type Doubts = Arc<[(i64, Vec<SpecDoubt>)]>;

/// One condition of a format that answered unknown for a release, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecDoubt {
    /// `Implementation 'name'`.
    pub spec: String,
    pub why: String,
}

impl Formats {
    /// For every format that is unknown for `r`, the conditions that made it so: those that
    /// answered unknown in a group that answered unknown. Off the judging path (only unsure
    /// releases are asked about), remembered like the matches.
    pub fn doubts(&self, r: &Release<'_>) -> Doubts {
        let key = (r.title.to_owned(), r.size, r.facts.clone());
        if let Some(hit) = self.doubts_memo.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return hit.clone();
        }
        let simple = (self.kind == ArrKind::Radarr).then(|| simple_title(r.title)).flatten();
        let simple = simple.as_deref();
        let mut out = Vec::new();
        for f in &self.formats {
            if self.format(f, r, simple) != Tri::Unknown {
                continue;
            }
            let mut specs = Vec::new();
            for g in &f.groups {
                let answers: Vec<Tri> = g.iter().map(|s| self.spec(s, r, simple)).collect();
                let required =
                    g.iter().zip(&answers).filter(|(s, _)| s.required).fold(Tri::Pass, |a, (_, t)| a.and(*t));
                let any = answers.iter().fold(Tri::Fail, |a, t| a.or(*t));
                if required.and(any) != Tri::Unknown {
                    continue;
                }
                for (s, _) in g.iter().zip(&answers).filter(|(_, t)| **t == Tri::Unknown) {
                    specs.push(SpecDoubt { spec: s.label.clone(), why: self.spec_why(s, r, simple) });
                }
            }
            out.push((f.id, specs));
        }
        let out: Doubts = out.into();
        let mut memo = self.doubts_memo.lock().unwrap_or_else(|e| e.into_inner());
        if memo.len() >= MEMO_MAX {
            memo.clear();
        }
        memo.insert(key, out.clone());
        out
    }

    /// Why a condition that answered unknown did.
    fn spec_why(&self, s: &Spec, r: &Release<'_>, simple: Option<&str>) -> String {
        let limit = |p: &Pattern| p.blown().then(|| "pattern_limit".to_owned());
        match &s.check {
            Check::Unsupported(_, why) => (*why).to_owned(),
            Check::Title(p) => limit(p).unwrap_or_else(|| match simple {
                None if self.kind == ArrKind::Radarr => "no_single_year".to_owned(),
                _ => "name_changes_match".to_owned(),
            }),
            Check::Group(p) => limit(p).unwrap_or_else(|| {
                // Without a bracket the possible groups are known; one of them matches the pattern.
                if group_windows(r.title).is_some() { "group_may_match" } else { "no_group" }.to_owned()
            }),
            Check::Edition(p) => limit(p).unwrap_or_else(|| "edition_unknown".to_owned()),
            Check::Source(_) | Check::Resolution(_) | Check::Modifier(_) => match r.parsed.unparsed {
                Some(u) => format!("quality_unknown:{u}"),
                None => "quality_unknown".to_owned(),
            },
            Check::Size { .. } if r.size == 0 => "no_size".to_owned(),
            Check::Size { .. } => "size_at_limit".to_owned(),
            Check::Language { lang, .. } if *lang == ORIGINAL && r.facts.original.is_none() => {
                "original_language_unknown".to_owned()
            }
            Check::Language { .. } => match r.facts.languages_unknown {
                Some(u) => format!("languages:{}", u.as_str()),
                None => "languages_unknown".to_owned(),
            },
            Check::Flag(_) => "flags_unknown".to_owned(),
            Check::ReleaseType(_) => "release_type_unknown".to_owned(),
            Check::Year { .. } => "year_unknown".to_owned(),
        }
    }
}

fn tri(b: bool) -> Tri {
    if b { Tri::Pass } else { Tri::Fail }
}

fn not(t: Tri) -> Tri {
    match t {
        Tri::Pass => Tri::Fail,
        Tri::Fail => Tri::Pass,
        Tri::Unknown => Tri::Unknown,
    }
}

/// The title with everything before its year replaced by `A.Movie`, like Radarr's
/// `simpleReleaseTitle`. `None` when that cannot be done reliably: no year or more than one, or a
/// name with `_` (Radarr then keeps parts of the name).
pub fn simple_title(title: &str) -> Option<String> {
    // Radarr trims dashes and underscores from both ends first.
    let title = title.trim_matches(['-', '_']);
    // A group or a website in front: Radarr keeps parts of it and garbles others (spec §13 P10).
    if title.starts_with(['[', ' ']) || title.get(..4).is_some_and(|w| w.eq_ignore_ascii_case("www.")) {
        return None;
    }
    // It drops the extension of a file name.
    let title = SIMPLE_EXTENSIONS
        .iter()
        .find_map(|e| {
            title
                .len()
                .checked_sub(e.len())
                .and_then(|at| title.get(at..))
                .filter(|t| t.eq_ignore_ascii_case(e))
                .map(|_| &title[..title.len() - e.len()])
        })
        .unwrap_or(title);
    let [(at, _)] = years(title)[..] else { return None };
    if at < 2 || title[..at].contains('_') {
        return None;
    }
    // `Name (2020)` keeps the bracket with the year: `A Movie (2020)`.
    let (name_end, tail) = if title[..at].ends_with(['(', '[']) { (at - 1, at - 1) } else { (at, at) };
    // The character before the year, which need not be one byte (`『2019`).
    let sep = title[..name_end].chars().next_back()?;
    if name_end != at && !matches!(sep, ' ' | '.') {
        return None;
    }
    Some(format!("A{sep}Movie{sep}{}", &title[tail..]))
}

/// File extensions Radarr drops from the simple title (corpus); others stay in it.
const SIMPLE_EXTENSIONS: &[&str] =
    &[".mkv", ".mp4", ".avi", ".m4v", ".mov", ".wmv", ".m2ts", ".strm", ".nzb", ".par2", ".ts", ".iso"];

/// Every standalone `19xx`/`20xx` in a title, with its byte offset.
pub fn years(title: &str) -> Vec<(usize, i32)> {
    let bytes = title.as_bytes();
    (0..bytes.len().saturating_sub(3))
        .filter(|&i| {
            let word = &bytes[i..i + 4];
            let bounded_left = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let bounded_right = bytes.get(i + 4).is_none_or(|b| !b.is_ascii_alphanumeric());
            bounded_left && bounded_right && word.iter().all(u8::is_ascii_digit) && matches!(&word[..2], b"19" | b"20")
        })
        .filter_map(|i| Some((i, title[i..i + 4].parse().ok()?)))
        .collect()
}

/// The score interval of a release under `profile` (spec §6.3): formats not in the profile, or
/// scored 0, count nothing.
pub fn score(profile: &QualityProfile, matches: &[(i64, Tri)]) -> (i64, i64) {
    let mut low = 0i64;
    let mut high = 0i64;
    for item in &profile.format_items {
        if item.score == 0 {
            continue;
        }
        match matches.iter().find(|(id, _)| *id == item.format).map(|(_, t)| *t) {
            Some(Tri::Pass) => {
                low = low.saturating_add(item.score);
                high = high.saturating_add(item.score);
            }
            Some(Tri::Unknown) if item.score > 0 => high = high.saturating_add(item.score),
            Some(Tri::Unknown) => low = low.saturating_add(item.score),
            _ => {}
        }
    }
    (low, high)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::facts::Facts;
    use crate::filter::quality;

    fn cf(id: i64, specs: serde_json::Value) -> CustomFormat {
        serde_json::from_value(serde_json::json!({ "id": id, "name": format!("cf{id}"), "specifications": specs }))
            .unwrap()
    }

    fn spec(implementation: &str, value: serde_json::Value, required: bool, negate: bool) -> serde_json::Value {
        serde_json::json!({ "implementation": implementation, "required": required, "negate": negate,
                            "fields": [{ "name": "value", "value": value }] })
    }

    fn eval(kind: ArrKind, formats: &[CustomFormat], title: &str, size: u64) -> Vec<Tri> {
        eval_with(kind, formats, title, size, &Facts::default())
    }

    fn eval_with(kind: ArrKind, formats: &[CustomFormat], title: &str, size: u64, facts: &Facts) -> Vec<Tri> {
        let f = Formats::build(kind, formats);
        let parsed = quality::parse(title, kind);
        f.evaluate(&Release { title, size, parsed: &parsed, facts }).iter().map(|(_, t)| *t).collect()
    }

    #[test]
    fn doubts_name_the_unknown_conditions_and_why() {
        let formats = [
            // only the conditions of groups that stayed unknown are named
            cf(
                1,
                serde_json::json!([
                    spec("ReleaseTitleSpecification", "DVD9".into(), false, false),
                    spec("SourceSpecification", 7.into(), false, false)
                ]),
            ),
            // the unknown size cannot matter: the title group fails
            cf(
                2,
                serde_json::json!([spec("ReleaseTitleSpecification", "nomatch".into(), true, false),
                                     { "implementation": "SizeSpecification", "fields": [
                                       { "name": "min", "value": 1 }, { "name": "max", "value": 9 }] }]),
            ),
            cf(
                3,
                serde_json::json!([
                    spec("ReleaseGroupSpecification", "^GRP$".into(), false, false),
                    spec("FutureSpecification", 1.into(), false, false)
                ]),
            ),
            cf(4, serde_json::json!([spec("LanguageSpecification", 4.into(), false, false)])),
        ];
        let f = Formats::build(ArrKind::Sonarr, &formats);
        let title = "Show.S01E01.DVD9.XviD";
        let parsed = quality::parse(title, ArrKind::Sonarr);
        let facts = Facts { languages_unknown: Some(crate::filter::language::Unsure::NoItem), ..Facts::default() };
        let r = Release { title, size: 0, parsed: &parsed, facts: &facts };
        let got: Vec<(i64, Vec<(String, String)>)> = f
            .doubts(&r)
            .iter()
            .map(|(id, d)| (*id, d.iter().map(|s| (s.spec.clone(), s.why.clone())).collect()))
            .collect();
        let d = |spec: &str, why: &str| (spec.to_owned(), why.to_owned());
        assert_eq!(
            got,
            vec![
                (1, vec![d("SourceSpecification ''", "quality_unknown:marker:dvd9")]),
                // No word of the title is `GRP`: the group format fails, whatever group the *arr read.
                (4, vec![d("LanguageSpecification ''", "languages:no_item")]),
            ]
        );
        // A bracket is read in more ways: the group stays unknown.
        let bracketed = "[Group][Second] Show S01E01 DVD9 XviD";
        let parsed = quality::parse(bracketed, ArrKind::Sonarr);
        let r = Release { title: bracketed, size: 0, parsed: &parsed, facts: &facts };
        let got: Vec<_> =
            f.doubts(&r).iter().map(|(id, d)| (*id, d.iter().map(|s| s.why.clone()).collect::<Vec<_>>())).collect();
        assert!(got.contains(&(3, vec!["no_group".to_owned(), "not_supported".to_owned()])), "{got:?}");
        // remembered: the same answer again
        assert!(Arc::ptr_eq(&f.doubts(&r), &f.doubts(&r)));
    }

    #[test]
    fn groups_required_and_negate() {
        let title = "ReleaseTitleSpecification";
        let formats = [
            // two options of one type: either passes
            cf(
                1,
                serde_json::json!([
                    spec(title, "\\bDTS\\b".into(), false, false),
                    spec(title, "\\bTrueHD\\b".into(), false, false)
                ]),
            ),
            // a required one that fails sinks the group
            cf(
                2,
                serde_json::json!([
                    spec(title, "\\b1080p\\b".into(), true, false),
                    spec(title, "\\bx265\\b".into(), true, false)
                ]),
            ),
            // negate flips
            cf(3, serde_json::json!([spec(title, "x265".into(), false, true)])),
            // two types: both groups must match
            cf(
                4,
                serde_json::json!([
                    spec("ResolutionSpecification", 1080.into(), false, false),
                    spec(title, "\\bx264\\b".into(), false, false)
                ]),
            ),
            // no specifications matches everything, as in the *arr
            cf(5, serde_json::json!([])),
        ];
        let got = eval(ArrKind::Sonarr, &formats, "Show.S01E01.1080p.BluRay.DTS.x264-GRP", 0);
        assert_eq!(got, vec![Tri::Pass, Tri::Fail, Tri::Pass, Tri::Pass, Tri::Pass]);
    }

    #[test]
    fn unknown_parts_stay_unknown() {
        let formats = [
            cf(1, serde_json::json!([spec("FutureSpecification", 4.into(), false, false)])),
            cf(2, serde_json::json!([spec("ResolutionSpecification", 1080.into(), false, false)])),
            // an unknown option next to a passing one still passes; next to failing ones it is unknown
            cf(
                3,
                serde_json::json!([
                    spec("ReleaseTitleSpecification", "x264".into(), false, false),
                    spec("ReleaseTitleSpecification", "(?<x".into(), false, false)
                ]),
            ),
            cf(
                4,
                serde_json::json!([
                    spec("ReleaseTitleSpecification", "x265".into(), false, false),
                    spec("ReleaseTitleSpecification", "(?<x".into(), false, false)
                ]),
            ),
            // a required unknown can never make the group pass for sure
            cf(
                5,
                serde_json::json!([
                    spec("ReleaseTitleSpecification", "x264".into(), false, false),
                    spec("ReleaseTitleSpecification", "(?(?=a)ab|cd)".into(), true, false)
                ]),
            ),
            cf(6, serde_json::json!([spec("ReleaseGroupSpecification", "^GRP$".into(), false, false)])),
        ];
        // no resolution: quality unknown
        let got = eval(ArrKind::Sonarr, &formats, "Show.S01E01.DVD9.x264-", 0);
        assert_eq!(got, vec![Tri::Unknown, Tri::Unknown, Tri::Pass, Tri::Unknown, Tri::Unknown, Tri::Fail]);
        // (no word of the title is `GRP`, so the group cannot be it, whatever the *arr read)
        let f = Formats::build(ArrKind::Sonarr, &formats);
        assert_eq!(f.broken, vec!["cf3", "cf4", "cf5"]);
        assert!(f.unsupported.iter().any(|(n, c)| n == "FutureSpecification" && *c == 1));
    }

    #[test]
    fn the_groups_an_arr_could_read_are_words_or_two_joined_by_a_dash() {
        assert_eq!(
            group_windows("Show.-.05.1080p.WEB.H264-GRP-FTP").unwrap(),
            ["Show", "05", "1080p", "WEB", "H264", "H264-GRP", "GRP", "GRP-FTP", "FTP"]
        );
        assert_eq!(group_windows("A.B-").unwrap(), ["A", "B"]);
        assert_eq!(group_windows("").unwrap(), Vec::<&str>::new());
        // Brackets are read in more ways, and the engine does not know what a non-ASCII letter is to the *arr.
        assert!(group_windows("[Group] Show - 05").is_none());
        assert!(group_windows("Show.S01E05.Amélie-GRP").is_none());
        assert!(group_windows(&format!("{}-GRP", "ab.".repeat(200))).is_none());
    }

    #[test]
    fn a_group_the_parser_cannot_name_is_ruled_out_when_no_reading_matches() {
        let anchored = |id, g: &str, negate| {
            cf(id, serde_json::json!([spec("ReleaseGroupSpecification", g.into(), false, negate)]))
        };
        let formats = [
            anchored(1, "^SubsPlease$", false),
            anchored(2, "raws", false),
            anchored(3, "^SubsPlease$", true),
            anchored(4, "^(MSubs|GRP-FTP)$", false),
        ];
        let sonarr = |t| eval(ArrKind::Sonarr, &formats, t, 0);
        // `H264-GRP-FTP` and `MSubs-GRP` are groups of two parts to the *arr, or just the last: no
        // reading is `SubsPlease` or holds `raws`, so those formats fail, whichever the *arr reads.
        assert_eq!(sonarr("Show.-.05.720p.WEB.H264-GRP-FTP"), [Tri::Fail, Tri::Fail, Tri::Pass, Tri::Unknown]);
        // ... a word that is one of the readings keeps the answer open (the *arr may read none).
        assert_eq!(sonarr("Show.-.05.1080p.WEB.x264-GRP-Raws"), [Tri::Fail, Tri::Unknown, Tri::Pass, Tri::Fail]);
        assert_eq!(sonarr("SubsPlease.Show.-.05.1080p.WEB"), [Tri::Unknown, Tri::Fail, Tri::Unknown, Tri::Fail]);
        // A title ending in `WEB-DL` has no group; a bracket or a non-ASCII letter stays unknown.
        assert_eq!(sonarr("Show.-.05.1080p.WEB-DL"), [Tri::Fail, Tri::Fail, Tri::Pass, Tri::Fail]);
        assert_eq!(sonarr("[Group][Second] Show - 05 1080p"), [Tri::Unknown; 4]);
        assert_eq!(sonarr("Show.-.05.1080p.WEB.H264.Amélie-GRP"), [Tri::Unknown; 4]);
        // The diagnostics name why a reading still matches.
        let f = Formats::build(ArrKind::Sonarr, &formats);
        let parsed = quality::parse("Show.-.05.1080p.WEB.x264-GRP-Raws", ArrKind::Sonarr);
        let facts = Facts::default();
        let release = Release { title: "Show.-.05.1080p.WEB.x264-GRP-Raws", size: 0, parsed: &parsed, facts: &facts };
        let doubts = f.doubts(&release);
        let why: Vec<_> = doubts.iter().flat_map(|(_, specs)| specs.iter().map(|s| s.why.as_str())).collect();
        assert_eq!(why, ["group_may_match"]);
    }

    #[test]
    fn radarr_titles_without_the_name() {
        let formats = [
            cf(1, serde_json::json!([spec("ReleaseTitleSpecification", "\\bMatrix\\b".into(), false, false)])),
            cf(2, serde_json::json!([spec("ReleaseTitleSpecification", "\\bBluRay\\b".into(), false, false)])),
            cf(3, serde_json::json!([spec("ReleaseTitleSpecification", "\\bAmerican\\b".into(), false, false)])),
        ];
        // Radarr cannot say for a word in the name; the tags it can.
        assert_eq!(
            eval(ArrKind::Radarr, &formats, "The.Matrix.1999.1080p.BluRay.x264-GRP", 0),
            vec![Tri::Unknown, Tri::Pass, Tri::Fail]
        );
        // Sonarr matches the whole title.
        assert_eq!(
            eval(ArrKind::Sonarr, &formats, "The.Matrix.S01E01.1080p.BluRay.x264-GRP", 0),
            vec![Tri::Pass, Tri::Pass, Tri::Fail]
        );
        // no year, or two: unknown
        assert_eq!(
            eval(ArrKind::Radarr, &formats, "Blade.Runner.2049.2017.1080p.BluRay.x264-GRP", 0),
            vec![Tri::Unknown; 3]
        );
        assert_eq!(simple_title("Dune Part Two 2024 1080p.BluRay").as_deref(), Some("A Movie 2024 1080p.BluRay"));
        assert_eq!(simple_title("Blade_Runner_2017.1080p"), None);
        assert_eq!(simple_title("1999.1080p"), None);
        assert_eq!(simple_title("Movie『2019』1080p").as_deref(), Some("A『Movie『2019』1080p"));
        // The bracket of `(2024)` stays with the year, as Radarr keeps it (spec §13 P10).
        assert_eq!(simple_title("Dune Part Two (2024) 1080p").as_deref(), Some("A Movie (2024) 1080p"));
        assert_eq!(simple_title("Dune.Part.Two.[2024].1080p").as_deref(), Some("A.Movie.[2024].1080p"));
        assert_eq!(simple_title("Dune(2024) 1080p"), None);
        // A file name loses the extensions Radarr drops, and no others.
        assert_eq!(
            simple_title("Dune.2024.1080p.WEB.h264-GRP.mkv").as_deref(),
            Some("A.Movie.2024.1080p.WEB.h264-GRP")
        );
        assert_eq!(
            simple_title("Dune.2024.1080p.WEB.h264-GRP.M2TS").as_deref(),
            Some("A.Movie.2024.1080p.WEB.h264-GRP")
        );
        assert_eq!(
            simple_title("Dune.2024.1080p.WEB.h264-GRP.zip").as_deref(),
            Some("A.Movie.2024.1080p.WEB.h264-GRP.zip")
        );
        // A group or a website in front: Radarr keeps and garbles parts of it.
        assert_eq!(simple_title("[Group] Dune Part Two (2024) 1080p"), None);
        assert_eq!(simple_title("www.example.com - Dune Part Two 2024 1080p"), None);
    }

    #[test]
    fn sizes() {
        let formats = [cf(
            1,
            serde_json::json!([{ "implementation": "SizeSpecification", "required": false, "negate": false,
            "fields": [{ "name": "min", "value": 1 }, { "name": "max", "value": 10 }] }]),
        )];
        let t = "Show.S01E01.1080p.BluRay.x264-GRP";
        let g = 1024u64 * 1024 * 1024;
        assert_eq!(eval(ArrKind::Sonarr, &formats, t, 5 * g), vec![Tri::Pass]);
        assert_eq!(eval(ArrKind::Sonarr, &formats, t, 11 * g), vec![Tri::Fail]);
        assert_eq!(eval(ArrKind::Sonarr, &formats, t, 10 * g), vec![Tri::Unknown]);
        assert_eq!(eval(ArrKind::Sonarr, &formats, t, 0), vec![Tri::Unknown]);
    }

    #[test]
    fn languages_flags_and_the_rest() {
        let lang = |id: i64, except: bool, negate: bool| {
            serde_json::json!({ "implementation": "LanguageSpecification", "required": false, "negate": negate,
                "fields": [{ "name": "value", "value": id }, { "name": "exceptLanguage", "value": except }] })
        };
        let formats = [
            cf(1, serde_json::json!([lang(4, false, false)])),  // German
            cf(2, serde_json::json!([lang(1, true, false)])),   // not only English
            cf(3, serde_json::json!([lang(-2, false, false)])), // Original
            cf(4, serde_json::json!([lang(4, false, true)])),   // negated German
            cf(5, serde_json::json!([spec("IndexerFlagSpecification", 1.into(), false, false)])),
            cf(6, serde_json::json!([spec("EditionSpecification", "^$".into(), false, false)])),
            cf(
                7,
                serde_json::json!([{ "implementation": "YearSpecification", "required": false, "negate": false,
                "fields": [{ "name": "min", "value": 1990 }, { "name": "max", "value": 2000 }] }]),
            ),
            cf(8, serde_json::json!([spec("ReleaseTypeSpecification", 3.into(), false, false)])),
            cf(9, serde_json::json!([lang(999, false, false)])), // a language this version lacks
        ];
        let t = "The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP";
        let sure = Facts {
            languages: Some(vec!["German", "English"]),
            languages_unknown: None,
            original: Some("English"),
            flags: Some(1 | 4),
            release_type: None,
            edition: Some(String::new()),
            year: Some(1999),
        };
        use Tri::{Fail, Pass, Unknown};
        let got = eval_with(ArrKind::Radarr, &formats, t, 0, &sure);
        // ReleaseType is Sonarr's: unknown in Radarr; id 999 is unknown too
        assert_eq!(got, vec![Pass, Pass, Pass, Fail, Pass, Pass, Pass, Unknown, Unknown]);
        let english = Facts { languages: Some(vec!["English"]), original: Some("Japanese"), ..sure.clone() };
        let got = eval_with(ArrKind::Radarr, &formats, t, 0, &english);
        assert_eq!(&got[..4], &[Fail, Fail, Fail, Pass]);
        // nothing known: every new condition is unknown
        let got = eval_with(ArrKind::Radarr, &formats, t, 0, &Facts::default());
        assert_eq!(got, vec![Unknown; 9]);
        let f = Formats::build(ArrKind::Radarr, &formats);
        assert!(f.broken.is_empty(), "{:?}", f.broken);
        let season = Facts { release_type: Some(3), ..Facts::default() };
        assert_eq!(eval_with(ArrKind::Sonarr, &formats[7..8], "Show.S01.1080p", 0, &season), vec![Pass]);
    }

    #[test]
    fn a_runaway_pattern_is_disabled() {
        let formats =
            [cf(1, serde_json::json!([spec("ReleaseTitleSpecification", "(\\w+)*\\1b".into(), false, false)]))];
        let f = Formats::build(ArrKind::Sonarr, &formats);
        let title = format!("{}c", "a".repeat(400));
        let parsed = quality::parse(&title, ArrKind::Sonarr);
        let facts = Facts::default();
        let r = Release { title: &title, size: 0, parsed: &parsed, facts: &facts };
        assert_eq!(f.evaluate(&r)[0].1, Tri::Unknown);
        assert_eq!(f.blown(), 1);
        // it is not run again: even a title it would match at once stays unknown
        let easy = Release { title: "aab", size: 0, parsed: &parsed, facts: &facts };
        assert_eq!(f.evaluate(&easy)[0].1, Tri::Unknown);
        assert_eq!(f.blown(), 1);
    }

    #[test]
    fn score_intervals() {
        let profile: QualityProfile = serde_json::from_value(serde_json::json!({
            "id": 1, "formatItems": [
                { "format": 1, "score": 100 }, { "format": 2, "score": -50 }, { "format": 3, "score": 30 },
                { "format": 4, "score": -1000 }, { "format": 5, "score": 0 }
            ]
        }))
        .unwrap();
        let m = [(1, Tri::Pass), (2, Tri::Pass), (3, Tri::Unknown), (4, Tri::Unknown), (5, Tri::Pass)];
        assert_eq!(score(&profile, &m), (100 - 50 - 1000, 100 - 50 + 30));
        assert_eq!(score(&profile, &[]), (0, 0));
    }
}
