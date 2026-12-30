//! Custom formats evaluated the *arr's way, with three values (docs/specs/release-filter.md §6):
//! a format predatarr cannot evaluate with certainty is `Unknown`, never guessed.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::arr::MainKind;
use crate::arr::models::{CustomFormat, QualityProfile, Specification};
use crate::rules::Tri;

use super::facts::{self, Episodes, Facts, Needs, Source};
use super::language::{self, Lang, MediaFacts, ORIGINAL, UNKNOWN};
pub use super::pattern::{MAX_PATTERN, Pattern};
use super::quality::{self, Parsed};
use super::title;

/// Most specifications compiled per instance; the rest are unknown.
pub const MAX_SPECS: usize = 2000;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// Sizes this close to a size limit are unknown (rounding in the *arr is not ours).
const SIZE_SLACK: f64 = 1024.0 * 1024.0;
/// Each format with its match, by id.
pub type Matches = Arc<[(i64, Tri)]>;
/// Results remembered per instance and [`Memo`].
const MEMO_MAX: usize = 20_000;

/// Results by what they were made from. Emptied when full.
struct Memo<K, V>(Mutex<HashMap<K, V>>);

impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<K: Eq + Hash, V: Clone> Memo<K, V> {
    /// The lock is not held while `make` runs.
    fn get(&self, key: K, make: impl FnOnce() -> V) -> V {
        if let Some(hit) = self.0.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return hit.clone();
        }
        let made = make();
        let mut memo = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if memo.len() >= MEMO_MAX {
            memo.clear();
        }
        memo.insert(key, made.clone());
        made
    }
}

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

/// What the *arr may match a release's name patterns on, worked out once per release.
struct Seen<'a> {
    /// For title patterns: Radarr's simple title (spec §13 P5), Sonarr's title without its extension.
    /// `None` when they are not known.
    titles: Option<Vec<Cow<'a, str>>>,
    /// For group patterns when the group is not sure ([`title::possible_groups`]).
    groups: Option<Vec<String>>,
}

/// The one answer to all of them, else unknown.
fn agreed(mut answers: impl Iterator<Item = Tri>) -> Tri {
    match answers.next() {
        Some(first) if answers.all(|a| a == first) => first,
        _ => Tri::Unknown,
    }
}

/// The custom formats of one instance, compiled.
pub struct Formats {
    kind: MainKind,
    formats: Vec<Format>,
    /// Specifications that are always unknown, by implementation (for the report).
    pub unsupported: Vec<(String, usize)>,
    /// Names of formats with a pattern that did not compile.
    pub broken: Vec<String>,
    blown: AtomicU64,
    /// The release facts the conditions read.
    pub needs: Needs,
    // RSS polls and cache hits bring the same releases again and again.
    names: Memo<String, Arc<Name>>,
    facts: Memo<FactsKey, Facts>,
    matches: Memo<(String, u64, Facts), Matches>,
    /// The unknown conditions of each unknown format, for the diagnostics.
    doubts: Memo<(String, u64, Facts), Doubts>,
}

/// What a release's name says by itself.
struct Name {
    parsed: Parsed,
    /// Sonarr's.
    episodes: Option<Episodes>,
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
    pub fn build(kind: MainKind, formats: &[CustomFormat]) -> Self {
        let mut out = Self {
            kind,
            formats: Vec::new(),
            unsupported: Vec::new(),
            broken: Vec::new(),
            blown: AtomicU64::new(0),
            needs: Needs::default(),
            names: Memo::default(),
            facts: Memo::default(),
            matches: Memo::default(),
            doubts: Memo::default(),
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
                    let radarr = kind == MainKind::Radarr;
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
        out.formats.sort_by_key(|f| f.id);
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

    /// A group pattern's answer. No group matches no pattern, not even one for the empty text.
    fn group(&self, p: &Pattern, group: &str) -> Tri {
        if group.is_empty() { Tri::Fail } else { self.pattern(p, group) }
    }

    fn seen<'a>(&self, r: &Release<'a>) -> Seen<'a> {
        Seen {
            titles: match self.kind {
                MainKind::Radarr => title::simple_title(r.title).map(|t| vec![Cow::Owned(t)]),
                MainKind::Sonarr => title::sonarr_titles(r.title),
            },
            groups: r.parsed.group.is_none().then(|| title::possible_groups(r.title, self.kind)).flatten(),
        }
    }

    fn spec(&self, s: &Spec, r: &Release<'_>, seen: &Seen<'_>) -> Tri {
        let q = r.parsed.quality;
        let raw = match &s.check {
            Check::Unsupported(..) => Tri::Unknown,
            Check::Title(p) => agreed(seen.titles.iter().flatten().map(|t| self.pattern(p, t))),
            Check::Group(p) => match &r.parsed.group {
                Some(g) => self.group(p, g),
                None => agreed(seen.groups.iter().flatten().map(|g| self.group(p, g))),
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

    /// Every format with its match: `Pass`, `Fail` or `Unknown`.
    pub fn evaluate(&self, r: &Release<'_>) -> Matches {
        self.matches.get((r.title.to_owned(), r.size, r.facts.clone()), || {
            let seen = self.seen(r);
            self.formats.iter().map(|f| (f.id, self.format(f, r, &seen))).collect()
        })
    }

    fn name(&self, title: &str, version: Option<super::Version>) -> Arc<Name> {
        self.names.get(title.to_owned(), || {
            let episodes = (self.kind == MainKind::Sonarr).then(|| facts::episodes_since(title, version)).flatten();
            Arc::new(Name { parsed: quality::parse_since(title, self.kind, version), episodes })
        })
    }

    /// The episodes a Sonarr release is for, when that is sure.
    pub fn episodes(&self, title: &str, version: Option<super::Version>) -> Option<Episodes> {
        self.name(title, version).episodes.clone()
    }

    /// The quality, revision and group of a release, and the facts (spec §6.5) that these conditions read.
    pub fn read(&self, s: &Source<'_>) -> (Parsed, Facts) {
        let name = self.name(s.title, s.version);
        let relevant = |k: &str| {
            ["language", "downloadvolumefactor", "uploadvolumefactor", "tag"].iter().any(|n| k.eq_ignore_ascii_case(n))
        };
        let key = FactsKey {
            title: s.title.to_owned(),
            torrent: s.torrent,
            attrs: s.attrs.iter().filter(|(k, _)| relevant(k)).cloned().collect(),
            media: s.media.cloned(),
            episode_titles: facts::episode_titles(s, name.episodes.as_ref().filter(|_| self.needs.languages)),
            multi: s.multi.map(<[Lang]>::to_vec),
        };
        (name.parsed.clone(), self.facts.get(key, || facts::gather(s, self.needs)))
    }

    fn format(&self, f: &Format, r: &Release<'_>, seen: &Seen<'_>) -> Tri {
        let mut all = Tri::Pass;
        for g in &f.groups {
            // A group matches when no required spec fails and at least one spec passes. Required
            // specs go first, so a failing one ends the group early.
            let mut required = Tri::Pass;
            for s in g.iter().filter(|s| s.required) {
                required = required.and(self.spec(s, r, seen));
                if required == Tri::Fail {
                    return Tri::Fail;
                }
            }
            let mut any = Tri::Fail;
            for s in g {
                any = any.or(self.spec(s, r, seen));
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
    /// releases are asked about).
    pub fn doubts(&self, r: &Release<'_>) -> Doubts {
        self.doubts.get((r.title.to_owned(), r.size, r.facts.clone()), || self.doubts_of(r))
    }

    fn doubts_of(&self, r: &Release<'_>) -> Doubts {
        let seen = &self.seen(r);
        let mut out = Vec::new();
        for f in &self.formats {
            if self.format(f, r, seen) != Tri::Unknown {
                continue;
            }
            let mut specs = Vec::new();
            for g in &f.groups {
                let answers: Vec<Tri> = g.iter().map(|s| self.spec(s, r, seen)).collect();
                let required =
                    g.iter().zip(&answers).filter(|(s, _)| s.required).fold(Tri::Pass, |a, (_, t)| a.and(*t));
                let any = answers.iter().fold(Tri::Fail, |a, t| a.or(*t));
                if required.and(any) != Tri::Unknown {
                    continue;
                }
                for (s, _) in g.iter().zip(&answers).filter(|(_, t)| **t == Tri::Unknown) {
                    specs.push(SpecDoubt { spec: s.label.clone(), why: self.spec_why(s, r, seen) });
                }
            }
            out.push((f.id, specs));
        }
        out.into()
    }

    /// Why a condition that answered unknown did.
    fn spec_why(&self, s: &Spec, r: &Release<'_>, seen: &Seen<'_>) -> String {
        let limit = |p: &Pattern| p.blown().then(|| "pattern_limit".to_owned());
        match &s.check {
            Check::Unsupported(_, why) => (*why).to_owned(),
            Check::Title(p) => limit(p).unwrap_or_else(|| {
                if seen.titles.is_some() { "name_changes_match" } else { "name_not_sure" }.to_owned()
            }),
            // With the possible groups known, one of them matches the pattern and another does not.
            Check::Group(p) => limit(p)
                .unwrap_or_else(|| if seen.groups.is_some() { "group_may_match" } else { "no_group" }.to_owned()),
            Check::Edition(p) => limit(p).unwrap_or_else(|| "edition_unknown".to_owned()),
            Check::Source(_) | Check::Resolution(_) | Check::Modifier(_) => match r.parsed.unparsed {
                Some(u) => format!("quality_unknown:{}", u.as_str()),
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

/// The score interval of a release under `profile` (spec §6.3): formats not in the profile, or
/// scored 0, count nothing. `matches` are sorted by id, as [`Formats::evaluate`] gives them.
pub fn score(profile: &QualityProfile, matches: &[(i64, Tri)]) -> (i64, i64) {
    let mut low = 0i64;
    let mut high = 0i64;
    for item in &profile.format_items {
        if item.score == 0 {
            continue;
        }
        match matches.binary_search_by_key(&item.format, |(id, _)| *id).ok().map(|at| matches[at].1) {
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

    fn eval(kind: MainKind, formats: &[CustomFormat], title: &str, size: u64) -> Vec<Tri> {
        eval_with(kind, formats, title, size, &Facts::default())
    }

    fn eval_with(kind: MainKind, formats: &[CustomFormat], title: &str, size: u64, facts: &Facts) -> Vec<Tri> {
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
                    spec("ReleaseTitleSpecification", "HEVC".into(), false, false),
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
        let f = Formats::build(MainKind::Sonarr, &formats);
        let title = "Show.S01E01.WEB.HEVC.XviD";
        let parsed = quality::parse(title, MainKind::Sonarr);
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
                (1, vec![d("SourceSpecification ''", "quality_unknown:versions_differ")]),
                // No word of the title is `GRP`: the group format fails, whatever group the *arr read.
                (4, vec![d("LanguageSpecification ''", "languages:no_item")]),
            ]
        );
        // A bracket is read in more ways: the group stays unknown.
        let bracketed = "[Group][Second] Show S01E01 XviD";
        let parsed = quality::parse(bracketed, MainKind::Sonarr);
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
        let got = eval(MainKind::Sonarr, &formats, "Show.S01E01.1080p.BluRay.DTS.x264-GRP", 0);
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
        // SDTV to the first Sonarr 4, WEBDL-480p to the others: quality unknown
        let got = eval(MainKind::Sonarr, &formats, "Show.S01E01.WEB.HEVC.x264-", 0);
        assert_eq!(got, vec![Tri::Unknown, Tri::Unknown, Tri::Pass, Tri::Unknown, Tri::Unknown, Tri::Fail]);
        // (no word of the title is `GRP`, so the group cannot be it, whatever the *arr read)
        let f = Formats::build(MainKind::Sonarr, &formats);
        assert_eq!(f.broken, vec!["cf3", "cf4", "cf5"]);
        assert!(f.unsupported.iter().any(|(n, c)| n == "FutureSpecification" && *c == 1));
    }

    #[test]
    fn a_group_that_is_not_sure_is_judged_by_every_reading() {
        let anchored = |id, g: &str, negate| {
            cf(id, serde_json::json!([spec("ReleaseGroupSpecification", g.into(), false, negate)]))
        };
        let formats = [
            anchored(1, "^SubsPlease$", false),
            anchored(2, "raws", false),
            anchored(3, "^SubsPlease$", true),
            anchored(4, "^(MSubs|KCRT)$", false),
            anchored(5, "^(GRP|KCRT)$", false),
        ];
        let sonarr = |t| eval(MainKind::Sonarr, &formats, t, 0);
        use Tri::{Fail, Pass, Unknown};
        // `KCRT` is the group since Sonarr 4.0.15, `GRP` before.
        let title = "Show.S01E05.720p.WEB.H264-GRP.KCRT";
        assert_eq!(sonarr(title), [Fail, Fail, Pass, Unknown, Pass]);
        assert_eq!(sonarr("Amélie.S01E05.720p.WEB.H264-GRP.KCRT"), [Fail, Fail, Pass, Unknown, Pass]);
        // Behind a website the name is not followed: the group is any of its words, or none.
        let site = "www.site.org - SubsPlease Show S01E05 720p WEB H264-GRP";
        assert_eq!(sonarr(site), [Unknown, Fail, Unknown, Fail, Unknown]);
        // There a bracket or a non-ASCII letter leaves everything open.
        assert_eq!(sonarr("[Group][Second] Show - 05 1080p"), [Unknown; 5]);
        assert_eq!(sonarr("www.site.org - Amélie S01E05 720p WEB H264-GRP"), [Unknown; 5]);
        // A group the parser names, or surely none, is no question at all.
        assert_eq!(sonarr("Show.-.05.1080p.WEB.x264-GRP-Raws"), [Fail, Pass, Pass, Fail, Fail]);
        assert_eq!(sonarr("Show.-.05.1080p.WEB-DL"), [Fail, Fail, Pass, Fail, Fail]);
        // The diagnostics name why the answer is open.
        let f = Formats::build(MainKind::Sonarr, &formats[3..4]);
        let why = |title: &str| {
            let parsed = quality::parse(title, MainKind::Sonarr);
            let facts = Facts::default();
            let doubts = f.doubts(&Release { title, size: 0, parsed: &parsed, facts: &facts });
            doubts.iter().flat_map(|(_, specs)| specs.iter().map(|s| s.why.clone())).collect::<Vec<_>>()
        };
        assert_eq!(why(title), ["group_may_match"]);
        assert_eq!(why("[Group][Second] Show - 05 1080p"), ["no_group"]);
    }

    #[test]
    fn titles_are_matched_as_the_arr_has_them() {
        let formats = [r"\bMatrix\b", r"\bBluRay\b", r"\bDV\b"]
            .iter()
            .zip(1..)
            .map(|(p, id)| cf(id, serde_json::json!([spec("ReleaseTitleSpecification", (*p).into(), false, false)])))
            .collect::<Vec<_>>();
        let radarr = |t: &str| eval(MainKind::Radarr, &formats, t, 0);
        let sonarr = |t: &str| eval(MainKind::Sonarr, &formats, t, 0);
        use Tri::{Fail, Pass, Unknown};
        // Radarr replaces the movie's name first, so no word of it matches.
        assert_eq!(radarr("The.Matrix.1999.1080p.BluRay.x264-GRP"), [Fail, Pass, Fail]);
        assert_eq!(radarr("Blade.Runner.2049.2017.1080p.BluRay.x264-GRP"), [Fail, Pass, Fail]);
        assert_eq!(radarr("(Pack) The Matrix 1999 1080p BluRay"), [Unknown; 3], "no sure end of the name");
        // Sonarr matches the whole title.
        assert_eq!(sonarr("The.Matrix.S01E01.1080p.BluRay.x264-GRP"), [Pass, Pass, Fail]);
        // Both take a `.DV` at the end for the extension of a file, and drop it.
        assert_eq!(radarr("Movie.2020.2160p.WEB-DL.DV"), [Fail; 3]);
        assert_eq!(sonarr("Show.S01E01.2160p.WEB-DL.DV"), [Fail; 3]);
        assert_eq!(sonarr("Show.S01E01.2160p.WEB-DL.DV.H.265-GRP"), [Fail, Fail, Pass]);
    }

    /// `[Group] Name [05]` is rewritten to `[Group] Name - 05` before Sonarr's formats see it: a
    /// pattern that tells the two apart stays unknown.
    #[test]
    fn a_rewritten_anime_title_is_sure_only_where_both_forms_agree() {
        let title = "ReleaseTitleSpecification";
        let formats = [
            cf(1, serde_json::json!([spec(title, r"\b1080p\b".into(), false, false)])),
            cf(2, serde_json::json!([spec(title, r"\[05\]".into(), false, false)])),
        ];
        assert_eq!(eval(MainKind::Sonarr, &formats, "[Group] Show [05][1080p]", 0), [Tri::Pass, Tri::Unknown]);
        assert_eq!(eval(MainKind::Sonarr, &formats, "[Group] Show - 05 [1080p]", 0), [Tri::Pass, Tri::Fail]);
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
        assert_eq!(eval(MainKind::Sonarr, &formats, t, 5 * g), vec![Tri::Pass]);
        assert_eq!(eval(MainKind::Sonarr, &formats, t, 11 * g), vec![Tri::Fail]);
        assert_eq!(eval(MainKind::Sonarr, &formats, t, 10 * g), vec![Tri::Unknown]);
        assert_eq!(eval(MainKind::Sonarr, &formats, t, 0), vec![Tri::Unknown]);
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
        let got = eval_with(MainKind::Radarr, &formats, t, 0, &sure);
        // ReleaseType is Sonarr's: unknown in Radarr; id 999 is unknown too
        assert_eq!(got, vec![Pass, Pass, Pass, Fail, Pass, Pass, Pass, Unknown, Unknown]);
        let english = Facts { languages: Some(vec!["English"]), original: Some("Japanese"), ..sure.clone() };
        let got = eval_with(MainKind::Radarr, &formats, t, 0, &english);
        assert_eq!(&got[..4], &[Fail, Fail, Fail, Pass]);
        // nothing known: every new condition is unknown
        let got = eval_with(MainKind::Radarr, &formats, t, 0, &Facts::default());
        assert_eq!(got, vec![Unknown; 9]);
        let f = Formats::build(MainKind::Radarr, &formats);
        assert!(f.broken.is_empty(), "{:?}", f.broken);
        let season = Facts { release_type: Some(3), ..Facts::default() };
        assert_eq!(eval_with(MainKind::Sonarr, &formats[7..8], "Show.S01.1080p", 0, &season), vec![Pass]);
    }

    #[test]
    fn a_runaway_pattern_is_disabled() {
        let formats =
            [cf(1, serde_json::json!([spec("ReleaseTitleSpecification", "(\\w+)*\\1b".into(), false, false)]))];
        let f = Formats::build(MainKind::Sonarr, &formats);
        let title = format!("{}c", "a".repeat(400));
        let parsed = quality::parse(&title, MainKind::Sonarr);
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
    fn what_is_remembered_belongs_to_the_release_asked_about() {
        let f = Formats::build(
            MainKind::Sonarr,
            &[cf(1, serde_json::json!([spec("LanguageSpecification", 4.into(), false, false)]))],
        );
        let korean = MediaFacts { title: "Show".into(), year: None, original: Some("Korean") };
        let feed = [("language".to_owned(), "French".to_owned())];
        let titles = ["Show.S01E05.German.1080p.WEB.h264-GRP", "Show.S01E05.1080p.BluRay.x264-OTHER", "Show.S01.720p"];
        let named = |name: &str| {
            let mut t = facts::EpisodeTitles::default();
            t.insert(1, 5, name.to_owned());
            t
        };
        let episodes = [named("Pilot"), named("The German Doctor")];
        // Twice: the second time everything is known.
        for _ in 0..2 {
            for title in titles {
                for media in [None, Some(&korean)] {
                    for attrs in [&[][..], &feed] {
                        for named in &episodes {
                            let s = Source {
                                kind: MainKind::Sonarr,
                                version: None,
                                title,
                                attrs,
                                torrent: true,
                                media,
                                episode_titles: Some(named),
                                multi: None,
                            };
                            let fresh = (quality::parse(title, MainKind::Sonarr), facts::gather(&s, f.needs));
                            assert_eq!(f.read(&s), fresh, "{title} {attrs:?} {named:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_score_finds_its_formats_in_any_order() {
        let group = |id: i64, name: &str| {
            cf(id, serde_json::json!([spec("ReleaseGroupSpecification", name.into(), false, false)]))
        };
        let f = Formats::build(MainKind::Radarr, &[group(9, "^GRP$"), group(2, "^NOPE$"), group(5, "GR")]);
        let title = "Movie.2020.1080p.BluRay.x264-GRP";
        let parsed = quality::parse(title, MainKind::Radarr);
        let matches = f.evaluate(&Release { title, size: 0, parsed: &parsed, facts: &Facts::default() });
        assert_eq!(*matches, [(2, Tri::Fail), (5, Tri::Pass), (9, Tri::Pass)]);
        let profile: QualityProfile = serde_json::from_value(serde_json::json!({
            "id": 1, "formatItems": [
                { "format": 5, "score": 1 }, { "format": 9, "score": 10 }, { "format": 2, "score": 100 },
                { "format": 7, "score": 1000 }
            ]
        }))
        .unwrap();
        assert_eq!(score(&profile, &matches), (11, 11));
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
