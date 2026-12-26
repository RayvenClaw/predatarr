//! Why the release filter kept releases it was not sure about (docs/specs/release-filter.md
//! §7.1): per instance, since the start, counted by the rule that could not decide and by what
//! predatarr did not know (the quality parser's reason, the custom formats and their conditions,
//! the languages), with recent examples. In memory only; read through the API and the AI API.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use serde::Serialize;
use utoipa::ToSchema;

use super::formats::{Formats, Release, SpecDoubt};
use super::judge::{self, Doubt, FileFacts, QualityDoubt, Rule, Subject, UpgradeDoubt};
use super::limits::{Bounds, SizeDoubt, WordsDoubt};
use super::service::Counts;
use crate::arr::models::CustomFormat;
use crate::rules::Tri;

/// Distinct keys per counter; more fall into [`OTHER`].
const MAX_KEYS: usize = 500;
const OTHER: &str = "(other)";
/// Examples kept per key, and keys with examples.
const SAMPLES_PER_KEY: usize = 5;
const MAX_SAMPLE_KEYS: usize = 300;
/// The last unsure releases, whatever their reason.
pub const RECENT_KEEP: usize = 50;

/// Which releases a page is judged for (spec §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = FilterDiagScope)]
pub enum Scope {
    /// An RSS poll: every profile in use judges.
    Rss,
    /// An RSS release that surely names one library item: that item's profile judges.
    RssItem,
    /// A text search: every profile in use judges.
    TextSearch,
    /// Ids that name no library item: every profile in use judges.
    IdNotInLibrary,
    /// The item's profile is not known: every profile in use judges.
    ItemWithoutProfile,
    /// Sonarr: a series or season search (no episode, so no upgrade rule).
    SeasonSearch,
    /// An item search without a file the upgrade rule can use (none, not scored, or the switch
    /// is off).
    ItemWithoutFile,
    /// An item search with the upgrade rule on its file.
    ItemWithFile,
}

/// The counters of one scope.
#[derive(Debug, Clone, Copy, Default, Serialize, ToSchema)]
#[schema(as = FilterDiagTally)]
pub struct Tally {
    pub judged: u64,
    pub removed: u64,
    pub kept_sure: u64,
    pub kept_unsure: u64,
    pub kept_guard: u64,
    pub quality_not_allowed: u64,
    pub below_min_format_score: u64,
    pub not_an_upgrade: u64,
    pub size_limit: u64,
    pub release_profile: u64,
}

impl Tally {
    fn add(&mut self, c: &Counts) {
        let n = |v: i64| u64::try_from(v).unwrap_or(0);
        self.judged += n(c.judged);
        self.removed += n(c.removed);
        self.kept_unsure += n(c.kept_unknown);
        self.kept_guard += n(c.kept_guard);
        self.kept_sure += n(c.judged - c.removed - c.kept_unknown - c.kept_guard);
        self.quality_not_allowed += n(c.by_rule[0]);
        self.below_min_format_score += n(c.by_rule[1]);
        self.not_an_upgrade += n(c.by_rule[2]);
        self.size_limit += n(c.by_rule[3]);
        self.release_profile += n(c.by_rule[4]);
    }
}

/// What kept a release unsure: one key per rule that could not decide, and why.
pub fn routes(d: &Doubt) -> impl Iterator<Item = &'static str> {
    let quality = d.quality.map(|q| match q {
        QualityDoubt::Unparsed => "quality_unparsed",
        QualityDoubt::NotListed => "quality_not_listed",
    });
    let upgrade = d.upgrade.map(|u| match u {
        UpgradeDoubt::ReleaseQuality => "upgrade_release_quality",
        UpgradeDoubt::FileQuality => "upgrade_file_quality",
        UpgradeDoubt::Revision => "upgrade_revision",
        UpgradeDoubt::Score => "upgrade_score",
    });
    let size = d.size.map(|s| match s {
        SizeDoubt::Runtime => "size_runtime",
        SizeDoubt::Definition => "size_quality_not_listed",
    });
    let words = d.words.map(|w| match w {
        WordsDoubt::Indexer => "release_profile_indexer",
        WordsDoubt::Term => "release_profile_word",
    });
    quality.into_iter().chain(d.score.then_some("score")).chain(size).chain(words).chain(upgrade)
}

/// A custom format of one profile that was unknown for an example release.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = FilterDiagSampleFormat)]
pub struct SampleFormat {
    pub id: i64,
    pub name: String,
    pub score: i64,
    /// `Implementation 'name': why` of each condition that answered unknown.
    pub unknown: Vec<String>,
}

/// One judging profile's answer for an example release.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = FilterDiagSampleProfile)]
pub struct SampleProfile {
    pub id: i64,
    pub name: String,
    pub score_low: i64,
    pub score_high: i64,
    pub min_format_score: i64,
    /// The rule that rejects the release for sure, if one does.
    pub rule: Option<&'static str>,
    /// What this profile could not decide ([`routes`]).
    pub doubts: Vec<&'static str>,
    /// With a score doubt: the formats it scores that were unknown.
    pub formats: Vec<SampleFormat>,
}

/// An unsure release, as the filter saw it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = FilterDiagSample)]
pub struct Sample {
    pub at: i64,
    pub indexer_id: i64,
    pub scope: Scope,
    pub title: String,
    pub size: u64,
    /// The library item it was judged against, if any.
    pub item: Option<String>,
    /// The item's file, when the upgrade rule applied.
    pub file: Option<FileFacts>,
    pub quality: Option<&'static str>,
    /// Why the quality is unknown.
    pub quality_unparsed: Option<String>,
    pub group: Option<String>,
    pub languages: Option<Vec<&'static str>>,
    /// Why the languages are unknown (when a format needs them).
    pub languages_unknown: Option<&'static str>,
    /// Every rule that could not decide for some profile.
    pub routes: Vec<&'static str>,
    pub profiles: Vec<SampleProfile>,
}

/// One unsure release, diagnosed: the keys it counts under and its example.
pub struct Unsure {
    routes: BTreeSet<&'static str>,
    quality_unparsed: Option<String>,
    not_listed: Option<&'static str>,
    /// Formats unknown in a profile with a score doubt, with their unknown conditions.
    formats: BTreeMap<i64, Vec<SpecDoubt>>,
    languages: Option<&'static str>,
    profiles: Vec<i64>,
    sample: Sample,
}

/// Where an unsure release came from, for its example.
pub struct Context<'a> {
    pub at: i64,
    pub indexer_id: i64,
    pub scope: Scope,
    pub item: Option<&'a str>,
}

/// Why `release`, kept unsure for `subject`, could not be decided.
pub fn diagnose(
    subject: &Subject<'_>,
    formats: &Formats,
    names: &[CustomFormat],
    release: &Release<'_>,
    bounds: Bounds,
    cx: &Context<'_>,
) -> Unsure {
    let kind = subject.kind;
    let mut u = Unsure {
        routes: BTreeSet::new(),
        quality_unparsed: None,
        not_listed: None,
        formats: BTreeMap::new(),
        languages: None,
        profiles: Vec::new(),
        sample: Sample {
            at: cx.at,
            indexer_id: cx.indexer_id,
            scope: cx.scope,
            title: release.title.to_owned(),
            size: release.size,
            item: cx.item.map(str::to_owned),
            file: subject.file.cloned(),
            quality: release.parsed.quality.map(|q| q.name(kind)),
            quality_unparsed: release.parsed.unparsed.map(|w| w.as_str().to_owned()),
            group: release.parsed.group.clone().filter(|g| !g.is_empty()),
            languages: release.facts.languages.clone(),
            languages_unknown: release.facts.languages_unknown.map(|l| l.as_str()),
            routes: Vec::new(),
            profiles: Vec::new(),
        },
    };
    if subject.profiles.is_empty() {
        u.routes.insert("no_profiles");
        u.sample.routes = u.routes.iter().copied().collect();
        return u;
    }
    let matches = formats.evaluate(release);
    let answers = judge::each(subject, &matches, release.parsed, bounds);
    let doubts = answers.iter().any(|(_, _, a)| a.as_ref().is_err_and(|d| d.score)).then(|| formats.doubts(release));
    let name_of = |id: i64| names.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default();
    for (p, (low, high), answer) in &answers {
        let mut sp = SampleProfile {
            id: p.id,
            name: p.name.clone(),
            score_low: *low,
            score_high: *high,
            min_format_score: p.min_format_score,
            rule: answer.as_ref().ok().map(|r| Rule::as_str(*r)),
            doubts: Vec::new(),
            formats: Vec::new(),
        };
        if let Err(d) = answer
            && d.unsure()
        {
            u.profiles.push(p.id);
            sp.doubts = routes(d).collect();
            u.routes.extend(&sp.doubts);
            match d.quality {
                Some(QualityDoubt::Unparsed) => u.quality_unparsed.clone_from(&u.sample.quality_unparsed),
                Some(QualityDoubt::NotListed) => u.not_listed = u.sample.quality,
                None => {}
            }
            if d.score {
                for item in p.format_items.iter().filter(|i| i.score != 0) {
                    let unknown = matches.iter().any(|(id, t)| *id == item.format && *t == Tri::Unknown);
                    if !unknown {
                        continue;
                    }
                    let specs = doubts
                        .as_ref()
                        .and_then(|d| d.iter().find(|(id, _)| *id == item.format))
                        .map(|(_, s)| s.clone())
                        .unwrap_or_default();
                    if u.languages.is_none() {
                        u.languages = specs
                            .iter()
                            .find_map(|s| s.why.strip_prefix("languages:"))
                            .and_then(|w| release.facts.languages_unknown.map(|l| l.as_str()).filter(|l| *l == w));
                    }
                    sp.formats.push(SampleFormat {
                        id: item.format,
                        name: name_of(item.format),
                        score: item.score,
                        unknown: specs.iter().map(|s| format!("{}: {}", s.spec, s.why)).collect(),
                    });
                    u.formats.insert(item.format, specs);
                }
            }
        }
        u.sample.profiles.push(sp);
    }
    u.sample.routes = u.routes.iter().copied().collect();
    u
}

#[derive(Default)]
struct Counter(HashMap<String, u64>);

impl Counter {
    fn add(&mut self, key: &str) {
        if let Some(c) = self.0.get_mut(key) {
            *c += 1;
            return;
        }
        let key = if self.0.len() >= MAX_KEYS { OTHER } else { key };
        *self.0.entry(key.to_owned()).or_default() += 1;
    }

    fn top(&self) -> Vec<KeyCount> {
        let mut v: Vec<KeyCount> = self.0.iter().map(|(k, c)| KeyCount { key: k.clone(), count: *c }).collect();
        v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.key.cmp(&b.key)));
        v
    }
}

#[derive(Default)]
struct FormatTally {
    /// Unsure releases in whose straddling score this format was unknown.
    unknown: u64,
    /// ... and was the only thing left to decide: knowing it alone would decide the release.
    only: u64,
    /// The conditions that answered unknown, `Implementation 'name': why`.
    specs: Counter,
}

/// The diagnostics of one instance.
#[derive(Default)]
pub struct Diag {
    since: i64,
    scopes: BTreeMap<Scope, Tally>,
    unsure: u64,
    routes: Counter,
    /// Releases with exactly one route: deciding that one would decide them.
    only: Counter,
    quality_unparsed: Counter,
    quality_not_listed: Counter,
    languages_unknown: Counter,
    upgrade: Counter,
    profiles: HashMap<i64, u64>,
    formats: HashMap<i64, FormatTally>,
    samples: HashMap<String, VecDeque<Sample>>,
    recent: VecDeque<Sample>,
}

impl Diag {
    pub fn new(now: i64) -> Self {
        Self { since: now, ..Self::default() }
    }

    /// KeyCount one page: its counters under its scope and every unsure release.
    pub fn page(&mut self, scope: Scope, c: &Counts, unsure: Vec<Unsure>) {
        self.scopes.entry(scope).or_default().add(c);
        for u in unsure {
            self.one(u);
        }
    }

    fn one(&mut self, u: Unsure) {
        self.unsure += 1;
        let mut keys: Vec<String> = Vec::new();
        for r in &u.routes {
            self.routes.add(r);
            keys.push(format!("route:{r}"));
            if r.starts_with("upgrade_") {
                self.upgrade.add(r);
            }
        }
        if let [only] = u.routes.iter().collect::<Vec<_>>()[..] {
            self.only.add(only);
        }
        if let Some(q) = &u.quality_unparsed {
            self.quality_unparsed.add(q);
            keys.push(format!("quality:{q}"));
        }
        if let Some(q) = u.not_listed {
            self.quality_not_listed.add(q);
            keys.push(format!("not_listed:{q}"));
        }
        if let Some(l) = u.languages {
            self.languages_unknown.add(l);
            keys.push(format!("languages:{l}"));
        }
        let only_score = u.routes.len() == 1 && u.routes.contains("score") && u.formats.len() == 1;
        let formats_full = self.formats.len() >= MAX_KEYS;
        for (id, specs) in &u.formats {
            if formats_full && !self.formats.contains_key(id) {
                continue;
            }
            let f = self.formats.entry(*id).or_default();
            f.unknown += 1;
            f.only += u64::from(only_score);
            for s in specs {
                f.specs.add(&format!("{}: {}", s.spec, s.why));
            }
            keys.push(format!("format:{id}"));
        }
        for p in &u.profiles {
            *self.profiles.entry(*p).or_default() += 1;
        }
        for key in keys {
            if self.samples.len() >= MAX_SAMPLE_KEYS && !self.samples.contains_key(&key) {
                continue;
            }
            let list = self.samples.entry(key).or_default();
            if list.len() >= SAMPLES_PER_KEY {
                list.pop_front();
            }
            list.push_back(u.sample.clone());
        }
        if self.recent.len() >= RECENT_KEEP {
            self.recent.pop_front();
        }
        self.recent.push_back(u.sample);
    }

    /// The report: `samples` picks the example keys to include (a key prefix, e.g. `format:12` or
    /// `route:`; none: only the key list), `recent` how many of the last unsure releases.
    pub fn report(
        &self,
        names: &[CustomFormat],
        profile_name: &dyn Fn(i64) -> Option<String>,
        samples: Option<&str>,
        recent: usize,
    ) -> Report {
        let mut formats: Vec<FormatReport> = self
            .formats
            .iter()
            .map(|(id, f)| FormatReport {
                id: *id,
                name: names.iter().find(|c| c.id == *id).map(|c| c.name.clone()).unwrap_or_default(),
                unknown: f.unknown,
                only: f.only,
                conditions: f.specs.top(),
            })
            .collect();
        formats.sort_by(|a, b| b.unknown.cmp(&a.unknown).then(a.id.cmp(&b.id)));
        let mut profiles: Vec<ProfileReport> = self
            .profiles
            .iter()
            .map(|(id, n)| ProfileReport { id: *id, name: profile_name(*id), unsure: *n })
            .collect();
        profiles.sort_by(|a, b| b.unsure.cmp(&a.unsure).then(a.id.cmp(&b.id)));
        let mut sample_keys: Vec<KeyCount> =
            self.samples.iter().map(|(k, v)| KeyCount { key: k.clone(), count: v.len() as u64 }).collect();
        sample_keys.sort_by(|a, b| a.key.cmp(&b.key));
        let picked = samples.map(|prefix| {
            let mut m: BTreeMap<String, Vec<Sample>> = BTreeMap::new();
            for (k, v) in self.samples.iter().filter(|(k, _)| k.starts_with(prefix)) {
                m.insert(k.clone(), v.iter().rev().cloned().collect());
            }
            m
        });
        Report {
            since: self.since,
            scopes: self.scopes.clone(),
            unsure: self.unsure,
            routes: self.routes.top(),
            only: self.only.top(),
            quality_unparsed: self.quality_unparsed.top(),
            quality_not_listed: self.quality_not_listed.top(),
            languages_unknown: self.languages_unknown.top(),
            upgrade: self.upgrade.top(),
            formats,
            profiles,
            sample_keys,
            samples: picked.unwrap_or_default(),
            recent: self.recent.iter().rev().take(recent).cloned().collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = FilterDiagCount)]
pub struct KeyCount {
    pub key: String,
    pub count: u64,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FilterDiagFormatReport)]
pub struct FormatReport {
    pub id: i64,
    pub name: String,
    pub unknown: u64,
    pub only: u64,
    pub conditions: Vec<KeyCount>,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FilterDiagProfileReport)]
pub struct ProfileReport {
    pub id: i64,
    pub name: Option<String>,
    pub unsure: u64,
}

/// What `GET /api/v1/instances/{id}/release-filter/diagnostics` answers, and the AI API's copy
/// of it (spec §7.1).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FilterDiagReport)]
pub struct Report {
    /// Unix seconds the counting started (the first judged page since the server started).
    pub since: i64,
    /// Every judgement, by scope.
    #[schema(value_type = std::collections::BTreeMap<String, Tally>)]
    pub scopes: BTreeMap<Scope, Tally>,
    /// Releases kept unsure.
    pub unsure: u64,
    /// Unsure releases per rule that could not decide (one release can count under several).
    pub routes: Vec<KeyCount>,
    /// Unsure releases with only one such rule.
    pub only: Vec<KeyCount>,
    /// Unsure releases per reason the quality parser gave up.
    pub quality_unparsed: Vec<KeyCount>,
    /// Unsure releases per parsed quality a judging profile does not list.
    pub quality_not_listed: Vec<KeyCount>,
    /// Unsure releases whose unknown languages left a scored language format unknown, per why.
    pub languages_unknown: Vec<KeyCount>,
    /// Unsure releases per reason the upgrade rule could not decide.
    pub upgrade: Vec<KeyCount>,
    /// Scored formats left unknown in a straddling score, most often first.
    pub formats: Vec<FormatReport>,
    /// Unsure releases per profile that could not decide.
    pub profiles: Vec<ProfileReport>,
    /// The example keys and how many examples each holds.
    pub sample_keys: Vec<KeyCount>,
    /// The examples of the keys asked for, newest first.
    pub samples: BTreeMap<String, Vec<Sample>>,
    /// The last unsure releases, newest first.
    pub recent: Vec<Sample>,
}
