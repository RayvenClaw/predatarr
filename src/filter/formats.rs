//! Custom formats evaluated the *arr's way, with three values (docs/specs/release-filter.md §6):
//! a format predatarr cannot evaluate with certainty is `Unknown`, never guessed.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::arr::ArrKind;
use crate::arr::models::{CustomFormat, QualityProfile, Specification};
use crate::rules::Tri;

use super::quality::Parsed;

/// Longest pattern compiled; longer ones are unknown.
pub const MAX_PATTERN: usize = 1000;
/// Most specifications compiled per instance; the rest are unknown.
pub const MAX_SPECS: usize = 2000;
const BACKTRACK_LIMIT: usize = 100_000;
const SIZE_LIMIT: usize = 1 << 20;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// Sizes this close to a size limit are unknown (rounding in the *arr is not ours).
const SIZE_SLACK: f64 = 1024.0 * 1024.0;
/// Each format with its match, in the order of the instance's formats.
pub type Matches = Arc<[(i64, Tri)]>;
/// Titles whose results are remembered per instance; the memo is emptied when full.
const MEMO_MAX: usize = 20_000;

/// A pattern from the *arr, compiled with bounds. Disabled for good after it once runs into the
/// backtracking limit (spec §6.4).
pub struct Pattern {
    re: fancy_regex::Regex,
    blown: AtomicBool,
}

impl Pattern {
    fn compile(src: &str) -> Option<Self> {
        // .NET character-class subtraction (`[a-z-[aeiou]]`) and `{,n}` (a literal there) compile in
        // Rust with another meaning; better unknown than a confident wrong answer.
        if src.len() > MAX_PATTERN || src.contains("-[") || src.contains("{,") {
            return None;
        }
        let re = fancy_regex::RegexBuilder::new(&format!("(?i){src}"))
            .backtrack_limit(BACKTRACK_LIMIT)
            .delegate_size_limit(SIZE_LIMIT)
            .delegate_dfa_size_limit(SIZE_LIMIT)
            .build()
            .ok()?;
        Some(Self { re, blown: AtomicBool::new(false) })
    }

    fn matches(&self, hay: &str) -> Tri {
        if self.blown.load(Ordering::Relaxed) {
            return Tri::Unknown;
        }
        match self.re.is_match(hay) {
            Ok(true) => Tri::Pass,
            Ok(false) => Tri::Fail,
            Err(_) => {
                self.blown.store(true, Ordering::Relaxed);
                Tri::Unknown
            }
        }
    }

    pub fn blown(&self) -> bool {
        self.blown.load(Ordering::Relaxed)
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
    /// Not evaluated: always unknown. Holds the implementation name for the report.
    Unsupported(String),
}

struct Spec {
    required: bool,
    negate: bool,
    check: Check,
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
    memo: Mutex<HashMap<(String, u64), Matches>>,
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
        };
        let mut budget = MAX_SPECS;
        for cf in formats {
            let mut groups: Vec<(String, Vec<Spec>)> = Vec::new();
            let mut broken = false;
            for s in &cf.specifications {
                let check = if budget == 0 {
                    Check::Unsupported(s.implementation.clone())
                } else {
                    budget -= 1;
                    let pattern = || field(s, "value").and_then(|v| v.as_str()).and_then(Pattern::compile);
                    let int = || field(s, "value").and_then(serde_json::Value::as_i64);
                    let compiled = match s.implementation.as_str() {
                        "ReleaseTitleSpecification" => pattern().map(Check::Title),
                        "ReleaseGroupSpecification" => pattern().map(Check::Group),
                        "SourceSpecification" => int().map(Check::Source),
                        "ResolutionSpecification" => int().map(Check::Resolution),
                        "QualityModifierSpecification" if kind == ArrKind::Radarr => int().map(Check::Modifier),
                        "SizeSpecification" => {
                            match (field(s, "min").and_then(|v| v.as_f64()), field(s, "max").and_then(|v| v.as_f64())) {
                                (Some(min), Some(max)) if min >= 0.0 && max >= min => Some(Check::Size { min, max }),
                                _ => None,
                            }
                        }
                        _ => Some(Check::Unsupported(s.implementation.clone())),
                    };
                    compiled.unwrap_or_else(|| {
                        broken = true;
                        Check::Unsupported(s.implementation.clone())
                    })
                };
                if let Check::Unsupported(name) = &check {
                    match out.unsupported.iter_mut().find(|(n, _)| n == name) {
                        Some((_, c)) => *c += 1,
                        None => out.unsupported.push((name.clone(), 1)),
                    }
                }
                let spec = Spec { required: s.required, negate: s.negate, check };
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

    fn spec(&self, s: &Spec, r: &Release<'_>, simple: Option<&str>) -> Tri {
        let q = r.parsed.quality;
        let raw = match &s.check {
            Check::Unsupported(_) => Tri::Unknown,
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
                None => Tri::Unknown,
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
        };
        if s.negate { not(raw) } else { raw }
    }

    /// Every format with its match: `Pass`, `Fail` or `Unknown`. Remembered per title and size:
    /// RSS polls and cache hits bring the same releases again and again.
    pub fn evaluate(&self, r: &Release<'_>) -> Matches {
        let key = (r.title.to_owned(), r.size);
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
    let bytes = title.as_bytes();
    let mut years = (0..bytes.len().saturating_sub(3)).filter(|&i| {
        let word = &bytes[i..i + 4];
        let bounded_left = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let bounded_right = bytes.get(i + 4).is_none_or(|b| !b.is_ascii_alphanumeric());
        bounded_left && bounded_right && word.iter().all(u8::is_ascii_digit) && matches!(&word[..2], b"19" | b"20")
    });
    let at = years.next()?;
    if years.next().is_some() || at < 2 || title[..at].contains('_') {
        return None;
    }
    let sep = &title[at - 1..at];
    Some(format!("A{sep}Movie{sep}{}", &title[at..]))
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
        let f = Formats::build(kind, formats);
        let parsed = quality::parse(title, kind);
        f.evaluate(&Release { title, size, parsed: &parsed }).iter().map(|(_, t)| *t).collect()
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
            cf(1, serde_json::json!([spec("LanguageSpecification", 4.into(), false, false)])),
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
                    spec("ReleaseTitleSpecification", "[a-z-[aeiou]]".into(), true, false)
                ]),
            ),
            cf(6, serde_json::json!([spec("ReleaseGroupSpecification", "^GRP$".into(), false, false)])),
        ];
        // no resolution: quality unknown
        let got = eval(ArrKind::Sonarr, &formats, "Show.S01E01.BluRay.x264-", 0);
        assert_eq!(got, vec![Tri::Unknown, Tri::Unknown, Tri::Pass, Tri::Unknown, Tri::Unknown, Tri::Unknown]);
        let f = Formats::build(ArrKind::Sonarr, &formats);
        assert_eq!(f.broken, vec!["cf3", "cf4", "cf5"]);
        assert!(f.unsupported.iter().any(|(n, c)| n == "LanguageSpecification" && *c == 1));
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
    fn a_runaway_pattern_is_disabled() {
        let formats =
            [cf(1, serde_json::json!([spec("ReleaseTitleSpecification", "(\\w+)*\\1b".into(), false, false)]))];
        let f = Formats::build(ArrKind::Sonarr, &formats);
        let title = format!("{}c", "a".repeat(400));
        let parsed = quality::parse(&title, ArrKind::Sonarr);
        let r = Release { title: &title, size: 0, parsed: &parsed };
        assert_eq!(f.evaluate(&r)[0].1, Tri::Unknown);
        assert_eq!(f.blown(), 1);
        // it is not run again: even a title it would match at once stays unknown
        let easy = Release { title: "aab", size: 0, parsed: &parsed };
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
