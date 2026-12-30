//! Targets and their evaluation (SPEC §4). Pure: no I/O.
//!
//! Evaluation is three-valued (Kleene), so missing data never masquerades as
//! a violation: a clause is Pass, Fail or Unknown; an alternative is the AND
//! of its clauses; `accept` is the OR of the alternatives.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use utoipa::ToSchema;

use crate::arr::ArrKind;
use crate::lang::{ExternalSub, Lang, Track};

pub const MAX_ALTERNATIVES: usize = 8;
pub const MAX_LANGS: usize = 16;
pub const NAME_MAX: usize = 64;
pub const RESOLUTIONS: &[u32] = &[480, 576, 720, 1080, 2160];

/// Violation kind bits, as stored in `finding.kinds`.
pub mod kinds {
    pub const MISSING: u8 = 1;
    pub const QUALITY: u8 = 2;
    pub const AUDIO: u8 = 4;
    pub const SUBTITLE: u8 = 8;

    pub fn names(bits: u8) -> Vec<&'static str> {
        [(MISSING, "missing"), (QUALITY, "quality"), (AUDIO, "audio"), (SUBTITLE, "subtitle")]
            .into_iter()
            .filter(|(b, _)| bits & b != 0)
            .map(|(_, n)| n)
            .collect()
    }

    pub fn from_name(name: &str) -> Option<u8> {
        match name {
            "missing" => Some(MISSING),
            "quality" => Some(QUALITY),
            "audio" => Some(AUDIO),
            "subtitle" => Some(SUBTITLE),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Schema (SPEC §4.1)
// ---------------------------------------------------------------------------

/// A language in a target: a code, or `$original` (the item's original language).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangRef {
    Original,
    Code(Lang),
}

impl Serialize for LangRef {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Original => s.serialize_str("$original"),
            Self::Code(l) => l.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for LangRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        if raw == "$original" {
            return Ok(Self::Original);
        }
        Lang::parse(&raw).map(Self::Code).ok_or_else(|| serde::de::Error::custom("unknown language code"))
    }
}

impl fmt::Display for LangRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Original => f.write_str("$original"),
            Self::Code(l) => write!(f, "{l}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    pub any_of: Option<Vec<LangRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    pub all_of: Option<Vec<LangRef>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubSource {
    Embedded,
    External,
    #[default]
    Any,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Forced {
    /// Forced subtitles don't count.
    #[default]
    Exclude,
    Include,
    Only,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sdh {
    #[default]
    Include,
    Exclude,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SubtitleRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    pub any_of: Option<Vec<LangRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>)]
    pub all_of: Option<Vec<LangRef>>,
    #[serde(default)]
    pub source: SubSource,
    #[serde(default)]
    pub forced: Forced,
    #[serde(default)]
    pub sdh: Sdh,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<SubtitleRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct QualityRule {
    /// Violation iff the *arr reports `qualityCutoffNotMet`.
    #[serde(default = "yes")]
    pub use_arr_cutoff: bool,
    /// 480, 576, 720, 1080 or 2160.
    #[serde(default)]
    pub min_resolution: Option<u32>,
    /// Violation iff the file's custom-format score is below this (SPEC §4.1). Judged only for a
    /// file whose score the *arr reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_cf_score: Option<i64>,
    /// Violation iff the file's custom-format score is below the quality profile's
    /// `cutoffFormatScore` (when that is above 0): the point where the *arr stops upgrading on
    /// custom formats.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub meets_cutoff_score: bool,
    /// Violation iff the file is a CAM, telesync, telecine, workprint or screener (DVDSCR)
    /// release, from the *arr's quality source and name. Absent on targets saved before the
    /// setting existed, which keep `false`; a new target created without it gets `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject_low_sources: Option<bool>,
}

/// Widest custom-format score a target may ask for.
pub const MAX_CF_SCORE: i64 = 1_000_000;

/// Whether the *arr's quality marks a pre-release or camera source: `source` is Radarr's
/// `cam`, `telesync`, `telecine` or `workprint`; a screener is a `dvd` source named DVDSCR.
pub fn low_source(q: &QualityInfo) -> bool {
    matches!(q.source.to_ascii_lowercase().as_str(), "cam" | "telesync" | "telecine" | "workprint")
        || q.name.eq_ignore_ascii_case("DVDSCR")
}

fn yes() -> bool {
    true
}

impl Default for QualityRule {
    fn default() -> Self {
        Self {
            use_arr_cutoff: true,
            min_resolution: None,
            min_cf_score: None,
            meets_cutoff_score: false,
            reject_low_sources: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UndeterminedAudio {
    #[default]
    Unknown,
    AssumeOriginal,
    Fail,
}

/// Hunt policy a target sets for its own items, over the instance's settings (SPEC §5.7). An unset
/// field uses the instance's value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct HuntOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunt_missing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunt_quality: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunt_audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_fix: Option<crate::settings::SubtitleFix>,
}

impl HuntOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// What a subtitle language counts as when nothing matched it but the subtitle data is unclear: an
/// embedded track without a language tag (`und`), an external file whose name names none, or
/// external subtitles not read yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UndeterminedSubtitles {
    /// Unknown: the item is neither ok nor a violation, and never hunted.
    #[default]
    Unknown,
    /// Missing: unclear data is no proof the subtitle is there.
    Fail,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDef {
    pub name: String,
    pub accept: Vec<Alternative>,
    #[serde(default)]
    pub quality: QualityRule,
    #[serde(default)]
    pub undetermined_audio: UndeterminedAudio,
    /// Absent on targets saved before the setting existed, which keep `unknown`; a new target
    /// created without it gets `fail` (SPEC §4.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undetermined_subtitles: Option<UndeterminedSubtitles>,
    /// Keep hunting until alternative 1–N passes. A file that passes only a
    /// later alternative is kept but stays an upgrade candidate. `None`: any
    /// alternative is enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_until: Option<u8>,
    /// Hunt policy for this target's items, over the instance's settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunt: Option<HuntOverrides>,
}

/// `any_of` xor `all_of`, as a typed set.
#[derive(Debug, Clone, Copy)]
enum Mode {
    Any,
    All,
}

fn lang_set<'a>(any_of: &'a Option<Vec<LangRef>>, all_of: &'a Option<Vec<LangRef>>) -> (Mode, &'a [LangRef]) {
    match (any_of, all_of) {
        (Some(v), _) => (Mode::Any, v),
        (None, Some(v)) => (Mode::All, v),
        (None, None) => (Mode::Any, &[]),
    }
}

fn validate_set(any_of: &Option<Vec<LangRef>>, all_of: &Option<Vec<LangRef>>) -> Result<(), &'static str> {
    match (any_of, all_of) {
        (Some(v), None) | (None, Some(v)) if (1..=MAX_LANGS).contains(&v.len()) => Ok(()),
        (Some(_), None) | (None, Some(_)) => Err("A language list must hold 1–16 languages."),
        _ => Err("Each audio/subtitles rule needs exactly one of any_of or all_of."),
    }
}

impl TargetDef {
    /// Enforce the schema limits (SPEC §4.1) and normalize the name.
    pub fn validate(&mut self) -> Result<(), &'static str> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty() || self.name.chars().count() > NAME_MAX || self.name.chars().any(char::is_control) {
            return Err("Name must be 1–64 characters without control characters.");
        }
        // None: any language will do, and only the quality is judged.
        if self.accept.len() > MAX_ALTERNATIVES {
            return Err("A target has at most 8 alternatives.");
        }
        for alt in &self.accept {
            if alt.audio.is_none() && alt.subtitles.is_none() {
                return Err("Each alternative needs an audio rule, a subtitles rule, or both.");
            }
            if let Some(a) = &alt.audio {
                validate_set(&a.any_of, &a.all_of)?;
            }
            if let Some(s) = &alt.subtitles {
                validate_set(&s.any_of, &s.all_of)?;
            }
        }
        if let Some(r) = self.quality.min_resolution
            && !RESOLUTIONS.contains(&r)
        {
            return Err("min_resolution must be 480, 576, 720, 1080 or 2160.");
        }
        // Nothing overridden is nothing stored.
        if self.hunt.as_ref().is_some_and(HuntOverrides::is_empty) {
            self.hunt = None;
        }
        if self.quality.min_cf_score.is_some_and(|n| !(-MAX_CF_SCORE..=MAX_CF_SCORE).contains(&n)) {
            return Err("min_cf_score must be between -1000000 and 1000000.");
        }
        if let Some(n) = self.upgrade_until
            && (n == 0 || usize::from(n) > self.accept.len())
        {
            return Err("upgrade_until must name one of the target's alternatives.");
        }
        Ok(())
    }

    /// The target as it holds for the files of this app: music and books have no audio or subtitle
    /// languages the app tells, and no resolution, so only their quality is judged. Readarr and
    /// Chaptarr list no custom-format score with a file either.
    pub fn for_kind(mut self, kind: Option<ArrKind>) -> Self {
        let Some(kind) = kind.filter(|k| k.works()) else { return self };
        self.accept.clear();
        self.upgrade_until = None;
        self.quality.min_resolution = None;
        self.quality.reject_low_sources = None;
        if kind != ArrKind::Lidarr {
            self.quality.min_cf_score = None;
            self.quality.meets_cutoff_score = false;
        }
        self
    }

    /// The subtitle policy in force: `unknown` when the target predates the setting.
    pub fn subtitle_policy(&self) -> UndeterminedSubtitles {
        self.undetermined_subtitles.unwrap_or_default()
    }

    /// The alternatives the hunt keeps searching for: the first `upgrade_until`, or all.
    pub fn preferred(&self) -> &[Alternative] {
        let n = self.upgrade_until.map_or(self.accept.len(), usize::from);
        &self.accept[..n.min(self.accept.len())]
    }

    pub fn has_subtitle_rule(&self) -> bool {
        self.accept.iter().any(|a| a.subtitles.is_some())
    }

    /// Whether any subtitle rule can be satisfied by external files.
    pub fn wants_external_subs(&self) -> bool {
        self.accept.iter().filter_map(|a| a.subtitles.as_ref()).any(|s| s.source != SubSource::Embedded)
    }

    /// Whether a preferred alternative can still be met when `possible` says which audio
    /// languages can be had. The original language always can, and so can an alternative that asks
    /// for no audio.
    pub fn reachable(&self, original: Option<Lang>, possible: impl Fn(Lang) -> bool) -> bool {
        let can = |r: &LangRef| match resolve(*r, original) {
            Some(l) => matches!(r, LangRef::Original) || possible(l),
            None => true,
        };
        self.accept.is_empty()
            || self.preferred().iter().any(|alt| {
                let Some(rule) = &alt.audio else { return true };
                match lang_set(&rule.any_of, &rule.all_of) {
                    (Mode::Any, langs) => langs.iter().any(can),
                    (Mode::All, langs) => langs.iter().all(can),
                }
            })
    }

    /// Audio languages any alternative asks for, `$original` resolved.
    pub fn audio_langs(&self, original: Option<Lang>) -> Vec<Lang> {
        audio_langs_of(&self.accept, original)
    }

    /// Audio languages the preferred alternatives ask for, `$original` resolved.
    pub fn preferred_audio_langs(&self, original: Option<Lang>) -> Vec<Lang> {
        audio_langs_of(self.preferred(), original)
    }

    /// The concrete audio languages of each preferred alternative, in the target's order. `$original`
    /// is left out (it is no language of its own), and so is an alternative left without one.
    pub fn preferred_audio_sets(&self) -> Vec<AudioSet> {
        self.preferred()
            .iter()
            .filter_map(|a| a.audio.as_ref())
            .filter_map(|a| {
                let (mode, refs) = lang_set(&a.any_of, &a.all_of);
                let mut langs: Vec<Lang> = Vec::new();
                for l in refs.iter().filter_map(|r| resolve(*r, None)) {
                    if !langs.contains(&l) {
                        langs.push(l);
                    }
                }
                (!langs.is_empty()).then_some(AudioSet { all: matches!(mode, Mode::All), langs })
            })
            .collect()
    }
}

/// The audio languages of one alternative: every one of them (`all_of`) or one of them (`any_of`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AudioSet {
    pub all: bool,
    pub langs: Vec<Lang>,
}

fn audio_langs_of(alts: &[Alternative], original: Option<Lang>) -> Vec<Lang> {
    let mut out: Vec<Lang> = alts
        .iter()
        .filter_map(|a| a.audio.as_ref())
        .flat_map(|a| lang_set(&a.any_of, &a.all_of).1.iter())
        .filter_map(|r| resolve(*r, original))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// A subtitle language a target accepts, with how forced and SDH tracks are treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WantedSub {
    pub lang: Lang,
    pub forced: Forced,
    pub sdh: Sdh,
}

impl TargetDef {
    /// Subtitle languages any alternative asks for, `$original` resolved, each with the
    /// forced/SDH policy of the first rule that names it.
    pub fn subtitle_wants(&self, original: Option<Lang>) -> Vec<WantedSub> {
        let mut out: Vec<WantedSub> = Vec::new();
        for rule in self.accept.iter().filter_map(|a| a.subtitles.as_ref()) {
            for lang in lang_set(&rule.any_of, &rule.all_of).1.iter().filter_map(|r| resolve(*r, original)) {
                if !out.iter().any(|w| w.lang == lang) {
                    out.push(WantedSub { lang, forced: rule.forced, sdh: rule.sdh });
                }
            }
        }
        out
    }
}

fn resolve(r: LangRef, original: Option<Lang>) -> Option<Lang> {
    match r {
        LangRef::Code(l) => Some(l),
        LangRef::Original => original,
    }
}

// ---------------------------------------------------------------------------
// Evidence: what predatarr knows about an item's file (SPEC §3.1)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct QualityInfo {
    pub name: String,
    /// Vertical resolution; 0 = unknown.
    pub resolution: u32,
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct FileEvidence {
    pub file_id: i64,
    pub relative_path: String,
    pub release_name: Option<String>,
    pub size: i64,
    /// `None`: the *arr has no mediaInfo for the file.
    pub audio: Option<Vec<Track>>,
    pub embedded_subs: Option<Vec<Track>>,
    /// `None`: not fetched (or the fetch failed).
    pub external_subs: Option<Vec<ExternalSub>>,
    /// Languages the *arr parsed from the release name.
    pub release_langs: Vec<Track>,
    pub quality: QualityInfo,
    pub cf_score: i64,
    pub cutoff_not_met: bool,
    /// The *arr reported both `cf_score` and `cutoff_not_met` (they are 0 and false otherwise).
    #[serde(default)]
    pub scored: bool,
    /// When a movie's `external_subs` were fetched (Unix seconds); reused for 24 h. An episode's are
    /// read with every sync of its series and have no date.
    #[serde(default)]
    pub external_fetched_at: Option<i64>,
    /// The *arr holds the file to be a revision of its quality: a PROPER, REPACK, v2 or REAL. While
    /// its "Propers and Repacks" is not "Do not Prefer", only a release marked at least as high,
    /// or one of a better quality, replaces such a file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub revised: bool,
}

impl FileEvidence {
    /// Audio of which the file does not say the language: a track without a tag that names one, or
    /// no tag on any track (the *arr then reports none).
    pub fn untagged_audio(&self) -> bool {
        self.audio.as_ref().is_some_and(|a| a.is_empty() || a.iter().any(|t| t.lang.is_none() || t.declared))
    }

    /// Take `lang` as the language of the untagged audio, or with `None` go back to what the file
    /// says. Tracks with a tag are never touched, nor is a file without mediaInfo.
    pub fn declare_audio(&mut self, lang: Option<Lang>) {
        let Some(tracks) = &mut self.audio else { return };
        tracks.retain_mut(|t| {
            if t.declared {
                (t.lang, t.declared) = (None, false);
                return !t.raw.is_empty();
            }
            true
        });
        let Some(lang) = lang else { return };
        if tracks.is_empty() {
            tracks.push(Track { raw: String::new(), lang: None, declared: false });
        }
        for t in tracks.iter_mut().filter(|t| t.lang.is_none()) {
            (t.lang, t.declared) = (Some(lang), true);
        }
    }

    pub fn audio_langs(&self) -> Vec<Lang> {
        langs_of(self.audio.iter().flatten())
    }

    pub fn sub_langs(&self) -> Vec<Lang> {
        let mut out = langs_of(self.embedded_subs.iter().flatten());
        out.extend(self.external_subs.iter().flatten().filter_map(|s| s.lang));
        out.sort();
        out.dedup();
        out
    }
}

fn langs_of<'a>(tracks: impl Iterator<Item = &'a Track>) -> Vec<Lang> {
    let mut out: Vec<Lang> = tracks.filter_map(|t| t.lang).collect();
    out.sort();
    out.dedup();
    out
}

/// Item facts the evaluator needs besides the file.
#[derive(Default)]
pub struct Facts<'a> {
    pub monitored: bool,
    pub available: bool,
    pub original: Option<Lang>,
    pub file: Option<&'a FileEvidence>,
    /// The item's quality profile's `cutoffFormatScore`, when it has one above 0.
    pub cutoff_score: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub monitored_only: bool,
    pub skip_unreleased: bool,
}

// ---------------------------------------------------------------------------
// Evaluation (SPEC §4.2)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tri {
    Pass,
    Fail,
    Unknown,
}

impl Tri {
    pub fn and(self, other: Tri) -> Tri {
        match (self, other) {
            (Tri::Fail, _) | (_, Tri::Fail) => Tri::Fail,
            (Tri::Unknown, _) | (_, Tri::Unknown) => Tri::Unknown,
            _ => Tri::Pass,
        }
    }

    pub fn or(self, other: Tri) -> Tri {
        match (self, other) {
            (Tri::Pass, _) | (_, Tri::Pass) => Tri::Pass,
            (Tri::Unknown, _) | (_, Tri::Unknown) => Tri::Unknown,
            _ => Tri::Fail,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Excluded,
    Missing,
    Violation,
    Unknown,
    Ok,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Excluded => "excluded",
            Self::Missing => "missing",
            Self::Violation => "violation",
            Self::Unknown => "unknown",
            Self::Ok => "ok",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LangTrace {
    /// What the rule asked for: `deu`, or `$original` / `$original=eng`.
    pub want: String,
    pub result: Tri,
    /// Human-readable evidence: `track ger`, `release name`, `external Movie.de.srt`…
    pub via: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ClauseTrace {
    /// `audio` or `subtitles`.
    pub clause: String,
    /// `any_of` or `all_of`.
    pub mode: String,
    pub result: Tri,
    pub langs: Vec<LangTrace>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AlternativeTrace {
    pub result: Tri,
    pub clauses: Vec<ClauseTrace>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct QualityTrace {
    pub result: Tri,
    pub cutoff_not_met: bool,
    pub use_arr_cutoff: bool,
    pub resolution: u32,
    pub min_resolution: Option<u32>,
    /// The file's custom-format score, when the *arr reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cf_score: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_cf_score: Option<i64>,
    /// The profile's cutoff format score, when the target asks to meet it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutoff_score: Option<i64>,
    /// The file is a camera, telesync, telecine, workprint or screener source.
    #[serde(default)]
    pub low_source: bool,
}

/// The "why" behind a finding, shown in the item drawer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Trace {
    /// Why an item is excluded: `tag`, `unmonitored`, `unreleased`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excluded: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept: Option<Tri>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<AlternativeTrace>,
    /// The target's `upgrade_until`, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_until: Option<u8>,
    /// OR of alternatives 1–`upgrade_until`: what decides the status when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred: Option<Tri>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityTrace>,
    /// The file has no mediaInfo; a rescan may fill it in.
    #[serde(default)]
    pub media_info_missing: bool,
    /// Unclear subtitle data alone decides the status: with that data clear, the item would be ok
    /// if the subtitles are there and a violation if they are not.
    #[serde(default)]
    pub subtitles_unclear: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub status: Status,
    pub kinds: u8,
    /// The accepting alternative relied on release-name languages.
    pub inferred: bool,
    pub trace: Trace,
}

impl Finding {
    pub fn excluded(reason: &str) -> Self {
        Finding {
            status: Status::Excluded,
            kinds: 0,
            inferred: false,
            trace: Trace { excluded: Some(reason.into()), ..Trace::default() },
        }
    }
}

/// Every kind a waiver can take off: accepting the file waives them all.
pub const WAIVABLE: u8 = kinds::QUALITY | kinds::AUDIO | kinds::SUBTITLE;

/// Take the kinds `waived` off a finding (SPEC §4.4) and return those it took. A violation with
/// nothing left is ok, unless a check it did not waive could not tell (it is unknown then). An
/// unknown finding is ok when everything is waived (the file is accepted), or when unclear
/// subtitle data alone decides it and subtitles are waived. Missing and excluded findings stay.
pub fn waive(finding: &mut Finding, waived: u8) -> u8 {
    let waived = waived & WAIVABLE;
    if waived == 0 {
        return 0;
    }
    match finding.status {
        Status::Violation => {
            let took = finding.kinds & waived;
            finding.kinds &= !waived;
            if finding.kinds == 0 {
                let quality_unclear = finding.trace.quality.as_ref().is_some_and(|q| q.result == Tri::Unknown);
                let languages_unclear = finding.trace.preferred.or(finding.trace.accept) == Some(Tri::Unknown);
                let unclear = (quality_unclear && waived & kinds::QUALITY == 0)
                    || (languages_unclear && waived & (kinds::AUDIO | kinds::SUBTITLE) == 0);
                finding.status = if unclear && waived != WAIVABLE { Status::Unknown } else { Status::Ok };
                finding.inferred = false;
            }
            took
        }
        Status::Unknown if waived == WAIVABLE => {
            finding.status = Status::Ok;
            WAIVABLE
        }
        Status::Unknown if finding.trace.subtitles_unclear && waived & kinds::SUBTITLE != 0 => {
            finding.status = Status::Ok;
            kinds::SUBTITLE
        }
        _ => 0,
    }
}

/// What a subtitle language with unclear data counts as in one evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unclear {
    Unknown,
    Fail,
    /// Only to tell whether unclear data decides the status.
    Pass,
}

/// Evaluate an item. `target` is `None` when a tag maps the item to `exclude`.
pub fn evaluate(target: Option<&TargetDef>, facts: &Facts<'_>, policy: Policy) -> Finding {
    let Some(target) = target else { return Finding::excluded("tag") };
    let mode = match target.subtitle_policy() {
        UndeterminedSubtitles::Unknown => Unclear::Unknown,
        UndeterminedSubtitles::Fail => Unclear::Fail,
    };
    let (mut finding, unclear_used) = judge(target, facts, policy, mode);
    // Does unclear subtitle data alone decide it? Only then would clear data settle the item, so
    // the two extremes are judged, and only for the few items where unclear data was looked at.
    if unclear_used && matches!(finding.status, Status::Unknown | Status::Violation) {
        let as_present = judge(target, facts, policy, Unclear::Pass).0.status;
        let as_missing = match mode {
            Unclear::Fail => finding.status,
            _ => judge(target, facts, policy, Unclear::Fail).0.status,
        };
        finding.trace.subtitles_unclear =
            as_present != as_missing && as_present != Status::Unknown && as_missing != Status::Unknown;
    }
    finding
}

/// One evaluation; also whether a subtitle language came down to unclear data.
fn judge(target: &TargetDef, facts: &Facts<'_>, policy: Policy, unclear: Unclear) -> (Finding, bool) {
    if policy.monitored_only && !facts.monitored {
        return (Finding::excluded("unmonitored"), false);
    }
    if policy.skip_unreleased && !facts.available {
        return (Finding::excluded("unreleased"), false);
    }
    let Some(file) = facts.file else {
        let missing =
            Finding { status: Status::Missing, kinds: kinds::MISSING, inferred: false, trace: Trace::default() };
        return (missing, false);
    };

    let mut alternatives = Vec::with_capacity(target.accept.len());
    // Without an alternative every language is right.
    let none = if target.accept.is_empty() { Tri::Pass } else { Tri::Fail };
    let mut accept = none;
    let mut inferred = false;
    let mut audio_ok_subs_missing = false;
    let mut unclear_used = false;
    // Only the preferred alternatives decide the status; later ones still
    // show in the trace and let a download count as better (queue::verify).
    let until = target.preferred().len();
    let mut preferred = none;
    for (i, alt) in target.accept.iter().enumerate() {
        let mut clauses = Vec::new();
        let mut result = Tri::Pass;
        let mut alt_inferred = false;
        let mut non_sub = Tri::Pass;
        if let Some(rule) = &alt.audio {
            let (clause, used_release) = audio_clause(rule, target.undetermined_audio, facts.original, file);
            result = result.and(clause.result);
            non_sub = clause.result;
            alt_inferred = used_release;
            clauses.push(clause);
        }
        if let Some(rule) = &alt.subtitles {
            let (clause, used) = subtitle_clause(rule, facts.original, file, unclear);
            unclear_used |= used;
            result = result.and(clause.result);
            if i < until && non_sub == Tri::Pass && clause.result == Tri::Fail {
                audio_ok_subs_missing = true;
            }
            clauses.push(clause);
        }
        if result == Tri::Pass && accept != Tri::Pass {
            inferred = alt_inferred;
        }
        accept = accept.or(result);
        if i < until {
            preferred = preferred.or(result);
        }
        alternatives.push(AlternativeTrace { result, clauses });
    }

    let quality = quality_check(&target.quality, file, facts.cutoff_score);
    let mut bits = 0;
    if preferred == Tri::Fail {
        bits |= if audio_ok_subs_missing { kinds::SUBTITLE } else { kinds::AUDIO };
    }
    if quality.result == Tri::Fail {
        bits |= kinds::QUALITY;
    }
    let status = if bits != 0 {
        Status::Violation
    } else if preferred == Tri::Unknown || quality.result == Tri::Unknown {
        Status::Unknown
    } else {
        Status::Ok
    };
    let finding = Finding {
        status,
        kinds: bits,
        inferred: inferred && preferred == Tri::Pass,
        trace: Trace {
            excluded: None,
            accept: Some(accept),
            alternatives,
            upgrade_until: target.upgrade_until,
            preferred: target.upgrade_until.map(|_| preferred),
            quality: Some(quality),
            media_info_missing: file.audio.is_none() && !target.accept.is_empty(),
            subtitles_unclear: false,
        },
    };
    (finding, unclear_used)
}

fn want_label(r: LangRef, original: Option<Lang>) -> String {
    match (r, original) {
        (LangRef::Code(l), _) => l.to_string(),
        (LangRef::Original, Some(o)) => format!("$original={o}"),
        (LangRef::Original, None) => "$original".into(),
    }
}

fn combine(mode: Mode, results: impl Iterator<Item = Tri>) -> Tri {
    match mode {
        Mode::Any => results.fold(Tri::Fail, Tri::or),
        Mode::All => results.fold(Tri::Pass, Tri::and),
    }
}

/// Returns the clause trace and whether a Pass relied on release-name languages.
fn audio_clause(
    rule: &AudioRule,
    policy: UndeterminedAudio,
    original: Option<Lang>,
    file: &FileEvidence,
) -> (ClauseTrace, bool) {
    let (mode, refs) = lang_set(&rule.any_of, &rule.all_of);
    let tracks: &[Track] = file.audio.as_deref().unwrap_or(&[]);
    let all_undetermined = tracks.iter().all(|t| t.lang.is_none());
    let has_undetermined = file.audio.is_none() || all_undetermined || tracks.iter().any(|t| t.lang.is_none());

    let mut used_release = false;
    let langs: Vec<LangTrace> = refs
        .iter()
        .map(|&r| {
            let want = want_label(r, original);
            let Some(lang) = resolve(r, original) else {
                return LangTrace { want, result: Tri::Unknown, via: Some("original language unknown".into()) };
            };
            if let Some(t) = tracks.iter().find(|t| t.lang == Some(lang)) {
                return LangTrace { want, result: Tri::Pass, via: Some(format!("track {}", t.raw)) };
            }
            // Under `fail` only determined tracks count: a release name is a claim about the file,
            // not evidence from it, and must not pass what the target says to fail.
            if all_undetermined
                && policy != UndeterminedAudio::Fail
                && file.release_langs.iter().any(|t| t.lang == Some(lang))
            {
                used_release = true;
                return LangTrace { want, result: Tri::Pass, via: Some("release name".into()) };
            }
            if has_undetermined {
                let (result, via) = match (policy, original) {
                    (UndeterminedAudio::AssumeOriginal, Some(o)) if o == lang => {
                        (Tri::Pass, "undetermined track assumed original")
                    }
                    (UndeterminedAudio::AssumeOriginal, Some(_)) => (Tri::Fail, "undetermined track assumed original"),
                    (UndeterminedAudio::AssumeOriginal, None) => (Tri::Unknown, "original language unknown"),
                    (UndeterminedAudio::Fail, _) => (Tri::Fail, "undetermined audio counts as a failure"),
                    (UndeterminedAudio::Unknown, _) if file.audio.is_none() => (Tri::Unknown, "no mediaInfo"),
                    (UndeterminedAudio::Unknown, _) => (Tri::Unknown, "undetermined audio track"),
                };
                return LangTrace { want, result, via: Some(via.into()) };
            }
            LangTrace { want, result: Tri::Fail, via: None }
        })
        .collect();
    let result = combine(mode, langs.iter().map(|l| l.result));
    let mode_name = match mode {
        Mode::Any => "any_of",
        Mode::All => "all_of",
    };
    // A release-name match only matters if it decided the clause.
    let used_release = used_release && result == Tri::Pass;
    (ClauseTrace { clause: "audio".into(), mode: mode_name.into(), result, langs }, used_release)
}

/// Returns the clause trace and whether a language came down to unclear subtitle data.
fn subtitle_clause(
    rule: &SubtitleRule,
    original: Option<Lang>,
    file: &FileEvidence,
    unclear: Unclear,
) -> (ClauseTrace, bool) {
    let mut unclear_used = false;
    let (mode, refs) = lang_set(&rule.any_of, &rule.all_of);
    // Embedded tracks count as full, non-SDH subtitles (SPEC §3.1).
    let embedded_allowed = rule.source != SubSource::External && rule.forced != Forced::Only;
    let external_allowed = rule.source != SubSource::Embedded;
    let forced_ok = |forced: bool| match rule.forced {
        Forced::Exclude => !forced,
        Forced::Include => true,
        Forced::Only => forced,
    };
    let sdh_ok = |sdh: bool| rule.sdh == Sdh::Include || !sdh;
    let embedded_uncertain = file.embedded_subs.as_ref().is_none_or(|subs| subs.iter().any(|t| t.lang.is_none()));
    let external_uncertain = file.external_subs.as_ref().is_none_or(|subs| subs.iter().any(|s| s.lang.is_none()));

    let langs: Vec<LangTrace> = refs
        .iter()
        .map(|&r| {
            let want = want_label(r, original);
            let Some(lang) = resolve(r, original) else {
                return LangTrace { want, result: Tri::Unknown, via: Some("original language unknown".into()) };
            };
            if embedded_allowed && let Some(t) = file.embedded_subs.iter().flatten().find(|t| t.lang == Some(lang)) {
                return LangTrace { want, result: Tri::Pass, via: Some(format!("embedded {}", t.raw)) };
            }
            if external_allowed
                && let Some(s) = file
                    .external_subs
                    .iter()
                    .flatten()
                    .find(|s| s.lang == Some(lang) && forced_ok(s.forced) && sdh_ok(s.sdh))
            {
                let name = s.path.rsplit(['/', '\\']).next().unwrap_or(&s.path);
                return LangTrace { want, result: Tri::Pass, via: Some(format!("external {name}")) };
            }
            if (embedded_allowed && embedded_uncertain) || (external_allowed && external_uncertain) {
                unclear_used = true;
                let (result, via) = match unclear {
                    Unclear::Unknown => (Tri::Unknown, "subtitle data incomplete"),
                    Unclear::Fail => (Tri::Fail, "unclear subtitle data counts as missing"),
                    Unclear::Pass => (Tri::Pass, "unclear subtitle data assumed present"),
                };
                return LangTrace { want, result, via: Some(via.into()) };
            }
            LangTrace { want, result: Tri::Fail, via: None }
        })
        .collect();
    let result = combine(mode, langs.iter().map(|l| l.result));
    let mode_name = match mode {
        Mode::Any => "any_of",
        Mode::All => "all_of",
    };
    (ClauseTrace { clause: "subtitles".into(), mode: mode_name.into(), result, langs }, unclear_used)
}

fn quality_check(rule: &QualityRule, file: &FileEvidence, cutoff_score: Option<i64>) -> QualityTrace {
    let cutoff = if rule.use_arr_cutoff && file.cutoff_not_met { Tri::Fail } else { Tri::Pass };
    let resolution = match rule.min_resolution {
        None => Tri::Pass,
        Some(_) if file.quality.resolution == 0 => Tri::Unknown,
        Some(min) if file.quality.resolution < min => Tri::Fail,
        Some(_) => Tri::Pass,
    };
    // A score only counts when the *arr reported it: 0 also means "not scored".
    let asks_cutoff = rule.meets_cutoff_score && cutoff_score.is_some_and(|c| c > 0);
    let score = |floor: i64| match (file.scored, file.cf_score < floor) {
        (false, _) => Tri::Unknown,
        (true, true) => Tri::Fail,
        (true, false) => Tri::Pass,
    };
    let min_score = rule.min_cf_score.map_or(Tri::Pass, score);
    let meets_cutoff = if asks_cutoff { score(cutoff_score.unwrap_or(0)) } else { Tri::Pass };
    let low = rule.reject_low_sources == Some(true) && low_source(&file.quality);
    QualityTrace {
        result: cutoff.and(resolution).and(min_score).and(meets_cutoff).and(if low { Tri::Fail } else { Tri::Pass }),
        cutoff_not_met: file.cutoff_not_met,
        use_arr_cutoff: rule.use_arr_cutoff,
        resolution: file.quality.resolution,
        min_resolution: rule.min_resolution,
        cf_score: file.scored.then_some(file.cf_score),
        min_cf_score: rule.min_cf_score,
        cutoff_score: cutoff_score.filter(|_| asks_cutoff),
        low_source: low,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{parse_subtitle_filename, parse_track_list};

    fn spec_target() -> TargetDef {
        serde_json::from_value(serde_json::json!({
            "name": "German household",
            "accept": [
                { "audio": { "any_of": ["deu"] } },
                { "audio": { "any_of": ["$original"] },
                  "subtitles": { "any_of": ["deu"], "source": "any", "forced": "exclude", "sdh": "include" } }
            ],
            "quality": { "use_arr_cutoff": true, "min_resolution": null },
            "undetermined_audio": "unknown"
        }))
        .unwrap()
    }

    fn lang(c: &str) -> Lang {
        Lang::parse(c).unwrap()
    }

    fn file(audio: &str) -> FileEvidence {
        FileEvidence {
            relative_path: "Movie (2020)/Movie (2020).mkv".into(),
            audio: Some(parse_track_list(audio)),
            embedded_subs: Some(vec![]),
            external_subs: Some(vec![]),
            quality: QualityInfo { name: "Bluray-1080p".into(), resolution: 1080, source: "bluray".into() },
            ..FileEvidence::default()
        }
    }

    fn eval(target: &TargetDef, f: Option<&FileEvidence>, original: &str, available: bool) -> Finding {
        let facts = Facts { monitored: true, available, original: Some(lang(original)), file: f, ..Facts::default() };
        evaluate(Some(target), &facts, Policy { monitored_only: true, skip_unreleased: true })
    }

    fn summary(f: &Finding) -> (Status, Vec<&'static str>, bool) {
        (f.status, kinds::names(f.kinds), f.inferred)
    }

    /// SPEC §4.3, row by row.
    #[test]
    fn acceptance_table() {
        let t = spec_target();
        let ext = |names: &[&str]| {
            names.iter().map(|n| parse_subtitle_filename(n, Some("Movie"), &[]).unwrap()).collect::<Vec<_>>()
        };

        // audio eng, no subs → violation subtitle
        assert_eq!(summary(&eval(&t, Some(&file("eng")), "eng", true)), (Status::Violation, vec!["subtitle"], false));

        // audio ger/eng → ok
        assert_eq!(summary(&eval(&t, Some(&file("ger/eng")), "eng", true)), (Status::Ok, vec![], false));

        // audio und, release [German] → ok, inferred
        let mut f = file("und");
        f.release_langs = parse_track_list("German");
        assert_eq!(summary(&eval(&t, Some(&f), "eng", true)), (Status::Ok, vec![], true));

        // audio und, release [] → unknown
        assert_eq!(summary(&eval(&t, Some(&file("und")), "eng", true)), (Status::Unknown, vec![], false));

        // audio und, release [], assume_original, no subs → violation subtitle
        let mut assume = t.clone();
        assume.undetermined_audio = UndeterminedAudio::AssumeOriginal;
        assert_eq!(
            summary(&eval(&assume, Some(&file("und")), "eng", true)),
            (Status::Violation, vec!["subtitle"], false)
        );

        // audio eng, external Movie.de.forced.srt only → violation subtitle
        let mut f = file("eng");
        f.external_subs = Some(ext(&["Movie.de.forced.srt"]));
        assert_eq!(summary(&eval(&t, Some(&f), "eng", true)), (Status::Violation, vec!["subtitle"], false));

        // audio eng, external Movie.de.srt → ok
        let mut f = file("eng");
        f.external_subs = Some(ext(&["Movie.de.srt"]));
        assert_eq!(summary(&eval(&t, Some(&f), "eng", true)), (Status::Ok, vec![], false));

        // audio jpn (original jpn), embedded subs ger → ok via alternative 2 (ger→deu)
        let mut f = file("jpn");
        f.embedded_subs = Some(parse_track_list("ger"));
        let r = eval(&t, Some(&f), "jpn", true);
        assert_eq!(summary(&r), (Status::Ok, vec![], false));
        assert_eq!(r.trace.alternatives[0].result, Tri::Fail);
        assert_eq!(r.trace.alternatives[1].result, Tri::Pass);
        assert_eq!(r.trace.alternatives[1].clauses[1].langs[0].via.as_deref(), Some("embedded ger"));

        // audio fre → violation audio
        assert_eq!(summary(&eval(&t, Some(&file("fre")), "eng", true)), (Status::Violation, vec!["audio"], false));

        // no file, monitored, available → missing
        assert_eq!(summary(&eval(&t, None, "eng", true)), (Status::Missing, vec!["missing"], false));

        // no file, isAvailable: false → excluded
        let r = eval(&t, None, "eng", false);
        assert_eq!((r.status, r.trace.excluded.as_deref()), (Status::Excluded, Some("unreleased")));
    }

    #[test]
    fn kleene_tables() {
        use Tri::*;
        for (a, b, and, or) in [
            (Pass, Pass, Pass, Pass),
            (Pass, Fail, Fail, Pass),
            (Pass, Unknown, Unknown, Pass),
            (Fail, Fail, Fail, Fail),
            (Fail, Unknown, Fail, Unknown),
            (Unknown, Unknown, Unknown, Unknown),
        ] {
            assert_eq!(a.and(b), and, "{a:?} and {b:?}");
            assert_eq!(b.and(a), and);
            assert_eq!(a.or(b), or, "{a:?} or {b:?}");
            assert_eq!(b.or(a), or);
        }
    }

    #[test]
    fn exclusions_take_precedence() {
        let t = spec_target();
        let f = file("fre");
        let facts =
            |monitored, available| Facts { monitored, available, original: None, file: Some(&f), ..Facts::default() };
        let on = Policy { monitored_only: true, skip_unreleased: true };
        assert_eq!(evaluate(None, &facts(true, true), on).trace.excluded.as_deref(), Some("tag"));
        assert_eq!(evaluate(Some(&t), &facts(false, true), on).trace.excluded.as_deref(), Some("unmonitored"));
        let off = Policy { monitored_only: false, skip_unreleased: false };
        assert_eq!(evaluate(Some(&t), &facts(false, false), off).status, Status::Violation);
    }

    #[test]
    fn original_unknown_makes_clause_unknown() {
        let t = spec_target();
        let f = file("eng");
        let facts = Facts { monitored: true, available: true, original: None, file: Some(&f), ..Facts::default() };
        let r = evaluate(Some(&t), &facts, Policy { monitored_only: true, skip_unreleased: true });
        // alt1 fails (no deu); alt2 audio $original unknown → alt2 Unknown AND Fail(subs) = Fail.
        assert_eq!(r.trace.alternatives[1].clauses[0].result, Tri::Unknown);
        assert_eq!(r.status, Status::Violation);
        assert_eq!(kinds::names(r.kinds), ["audio"]);
    }

    #[test]
    fn missing_media_info_is_unknown_not_violation() {
        let t = spec_target();
        let mut f = file("");
        f.audio = None;
        f.embedded_subs = None;
        let r = eval(&t, Some(&f), "eng", true);
        assert_eq!(r.status, Status::Unknown);
        assert!(r.trace.media_info_missing);
    }

    #[test]
    fn undetermined_fail_policy() {
        let mut t = spec_target();
        t.undetermined_audio = UndeterminedAudio::Fail;
        assert_eq!(summary(&eval(&t, Some(&file("und")), "eng", true)).0, Status::Violation);
    }

    #[test]
    fn fail_policy_is_not_overridden_by_the_release_name() {
        let mut t = spec_target();
        let mut f = file("und");
        f.release_langs = parse_track_list("German");
        // Under the default policy the release name stands in for the undetermined track.
        assert_eq!(summary(&eval(&t, Some(&f), "eng", true)), (Status::Ok, vec![], true));
        t.undetermined_audio = UndeterminedAudio::Fail;
        assert_eq!(summary(&eval(&t, Some(&f), "eng", true)).0, Status::Violation);
        assert!(!eval(&t, Some(&f), "eng", true).inferred);
        // No mediaInfo at all: the same.
        f.audio = None;
        assert_eq!(summary(&eval(&t, Some(&f), "eng", true)).0, Status::Violation);
    }

    #[test]
    fn mixed_determined_and_undetermined_tracks_skip_release_fallback() {
        let t = spec_target();
        let mut f = file("eng/und");
        f.release_langs = parse_track_list("German");
        // eng is determined, so the release name isn't trusted; und → Unknown.
        assert_eq!(eval(&t, Some(&f), "eng", true).status, Status::Unknown);
    }

    #[test]
    fn all_of_needs_every_language() {
        let t: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "Dual", "accept": [{ "audio": { "all_of": ["deu", "eng"] } }]
        }))
        .unwrap();
        assert_eq!(eval(&t, Some(&file("ger/eng")), "eng", true).status, Status::Ok);
        assert_eq!(eval(&t, Some(&file("ger")), "eng", true).status, Status::Violation);
    }

    #[test]
    fn subtitle_source_forced_and_sdh() {
        let mk = |rule: serde_json::Value| -> TargetDef {
            serde_json::from_value(serde_json::json!({ "name": "S", "accept": [{ "subtitles": rule }] })).unwrap()
        };
        let mut f = file("eng");
        f.embedded_subs = Some(parse_track_list("ger"));
        f.external_subs = Some(vec![parse_subtitle_filename("Movie.en.sdh.srt", Some("Movie"), &[]).unwrap()]);

        let ext_only = mk(serde_json::json!({ "any_of": ["deu"], "source": "external" }));
        assert_eq!(eval(&ext_only, Some(&f), "eng", true).status, Status::Violation);
        let emb = mk(serde_json::json!({ "any_of": ["deu"], "source": "embedded" }));
        assert_eq!(eval(&emb, Some(&f), "eng", true).status, Status::Ok);
        let no_sdh = mk(serde_json::json!({ "any_of": ["eng"], "sdh": "exclude" }));
        assert_eq!(eval(&no_sdh, Some(&f), "eng", true).status, Status::Violation);
        let sdh = mk(serde_json::json!({ "any_of": ["eng"] }));
        assert_eq!(eval(&sdh, Some(&f), "eng", true).status, Status::Ok);
        let forced_only = mk(serde_json::json!({ "any_of": ["deu"], "forced": "only" }));
        assert_eq!(eval(&forced_only, Some(&f), "eng", true).status, Status::Violation);
        // A subtitles-only alternative that fails is a subtitle violation.
        assert_eq!(kinds::names(eval(&ext_only, Some(&f), "eng", true).kinds), ["subtitle"]);

        // External list not fetched → Unknown, not a violation.
        f.external_subs = None;
        assert_eq!(eval(&ext_only, Some(&f), "eng", true).status, Status::Unknown);
    }

    /// "German audio, or English audio with German subtitles": an English film whose subtitle data
    /// is unclear (an `und` track, or external subtitles not read yet).
    #[test]
    fn undetermined_subtitles_policy() {
        let mut t: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "deu or eng+deu subs",
            "accept": [{ "audio": { "any_of": ["deu"] } },
                       { "audio": { "any_of": ["eng"] }, "subtitles": { "any_of": ["deu"] } }]
        }))
        .unwrap();
        assert_eq!(t.undetermined_subtitles, None, "absent on old targets");
        assert_eq!(t.subtitle_policy(), UndeterminedSubtitles::Unknown);
        let mut und = file("eng");
        und.embedded_subs = Some(parse_track_list("und"));
        let mut unread = file("eng");
        unread.external_subs = None;

        for f in [&und, &unread] {
            // Today's behaviour: unknown, but flagged as decided by the subtitle data alone.
            let r = eval(&t, Some(f), "eng", true);
            assert_eq!(summary(&r), (Status::Unknown, vec![], false));
            assert!(r.trace.subtitles_unclear);
            assert_eq!(r.trace.alternatives[1].clauses[1].langs[0].via.as_deref(), Some("subtitle data incomplete"));
        }
        t.undetermined_subtitles = Some(UndeterminedSubtitles::Fail);
        for f in [&und, &unread] {
            let r = eval(&t, Some(f), "eng", true);
            assert_eq!(summary(&r), (Status::Violation, vec!["subtitle"], false));
            assert!(r.trace.subtitles_unclear);
            assert_eq!(
                r.trace.alternatives[1].clauses[1].langs[0].via.as_deref(),
                Some("unclear subtitle data counts as missing")
            );
        }
        // A real audio violation stays one under either policy, and is not put down to subtitles.
        let mut fre = file("fre");
        fre.embedded_subs = Some(parse_track_list("und"));
        for p in [None, Some(UndeterminedSubtitles::Fail)] {
            t.undetermined_subtitles = p;
            let r = eval(&t, Some(&fre), "eng", true);
            assert_eq!(summary(&r), (Status::Violation, vec!["audio"], false));
            assert!(!r.trace.subtitles_unclear);
        }
        // Clear data: a German track passes, no track fails, whatever the policy.
        let mut ger = file("eng");
        ger.embedded_subs = Some(parse_track_list("ger/und"));
        assert_eq!(eval(&t, Some(&ger), "eng", true).status, Status::Ok);
        t.undetermined_subtitles = None;
        assert_eq!(eval(&t, Some(&file("eng")), "eng", true).status, Status::Violation);
        // Unknown for another reason too (undetermined audio): not flagged.
        let mut both = file("und");
        both.embedded_subs = Some(parse_track_list("und"));
        let r = eval(&t, Some(&both), "eng", true);
        assert_eq!(r.status, Status::Unknown);
        assert!(!r.trace.subtitles_unclear);
        // The setting round-trips and only appears when set.
        assert!(serde_json::to_value(&t).unwrap().get("undetermined_subtitles").is_none());
        t.undetermined_subtitles = Some(UndeterminedSubtitles::Fail);
        assert_eq!(serde_json::to_value(&t).unwrap()["undetermined_subtitles"], "fail");
    }

    #[test]
    fn waivers_take_kinds_off() {
        let t = spec_target();
        // Audio and quality: waiving subtitles changes nothing, waiving audio leaves quality.
        let mut f = file("fre");
        f.cutoff_not_met = true;
        let mut r = eval(&t, Some(&f), "eng", true);
        assert_eq!(waive(&mut r, kinds::SUBTITLE), 0);
        assert_eq!(waive(&mut r, kinds::AUDIO), kinds::AUDIO);
        assert_eq!(summary(&r), (Status::Violation, vec!["quality"], false));
        assert_eq!(waive(&mut r, kinds::QUALITY), kinds::QUALITY);
        assert_eq!(r.status, Status::Ok);
        // A subtitle-only violation waived for subtitles is ok.
        let mut r = eval(&t, Some(&file("eng")), "eng", true);
        assert_eq!(waive(&mut r, kinds::SUBTITLE | kinds::MISSING), kinds::SUBTITLE);
        assert_eq!(r.status, Status::Ok);
        // Quality waived while the languages cannot be told: unknown, not ok.
        let mut f = file("und");
        f.cutoff_not_met = true;
        let mut r = eval(&t, Some(&f), "eng", true);
        assert_eq!(summary(&r), (Status::Violation, vec!["quality"], false));
        waive(&mut r, kinds::QUALITY);
        assert_eq!(r.status, Status::Unknown);
        // Accepting the file waives everything, unknown included.
        let mut r = eval(&t, Some(&file("und")), "eng", true);
        assert_eq!(waive(&mut r, WAIVABLE), WAIVABLE);
        assert_eq!(r.status, Status::Ok);
        // Unknown only for unclear subtitle data: a subtitle waiver settles it.
        let mut und = file("eng");
        und.embedded_subs = Some(parse_track_list("und"));
        let mut r = eval(&t, Some(&und), "eng", true);
        assert_eq!(r.status, Status::Unknown);
        assert!(r.trace.subtitles_unclear);
        assert_eq!(waive(&mut r, kinds::AUDIO), 0);
        assert_eq!(waive(&mut r, kinds::SUBTITLE), kinds::SUBTITLE);
        assert_eq!(r.status, Status::Ok);
        // Missing stays missing.
        let mut r = eval(&t, None, "eng", true);
        assert_eq!(waive(&mut r, WAIVABLE), 0);
        assert_eq!(r.status, Status::Missing);
    }

    #[test]
    fn quality_rules() {
        let mut t = spec_target();
        let mut f = file("ger");
        f.cutoff_not_met = true;
        assert_eq!(kinds::names(eval(&t, Some(&f), "eng", true).kinds), ["quality"]);
        t.quality.use_arr_cutoff = false;
        assert_eq!(eval(&t, Some(&f), "eng", true).status, Status::Ok);
        t.quality.min_resolution = Some(2160);
        assert_eq!(kinds::names(eval(&t, Some(&f), "eng", true).kinds), ["quality"]);
        f.quality.resolution = 0;
        assert_eq!(eval(&t, Some(&f), "eng", true).status, Status::Unknown);
        // Audio and quality together.
        let mut f = file("fre");
        f.cutoff_not_met = true;
        let t = spec_target();
        assert_eq!(kinds::names(eval(&t, Some(&f), "eng", true).kinds), ["quality", "audio"]);
    }

    #[test]
    fn custom_format_score_and_source_rules() {
        let mut t = spec_target();
        t.quality.use_arr_cutoff = false;
        let scored = |score: i64, source: &str, name: &str| {
            let mut f = file("ger");
            f.scored = true;
            f.cf_score = score;
            f.quality.source = source.into();
            f.quality.name = name.into();
            f
        };
        let kinds_of = |t: &TargetDef, f: &FileEvidence, cutoff: Option<i64>| {
            let facts =
                Facts { monitored: true, available: true, file: Some(f), cutoff_score: cutoff, ..Facts::default() };
            let r = evaluate(Some(t), &facts, Policy { monitored_only: true, skip_unreleased: true });
            (r.status, kinds::names(r.kinds), r.trace.quality.unwrap())
        };
        // Floor: below it is a quality violation, at it is fine, unscored is unknown.
        t.quality.min_cf_score = Some(100);
        assert_eq!(kinds_of(&t, &scored(99, "bluray", "Bluray-1080p"), None).0, Status::Violation);
        assert_eq!(kinds_of(&t, &scored(99, "bluray", "Bluray-1080p"), None).1, ["quality"]);
        assert_eq!(kinds_of(&t, &scored(100, "bluray", "Bluray-1080p"), None).0, Status::Ok);
        let mut unscored = scored(0, "bluray", "Bluray-1080p");
        unscored.scored = false;
        assert_eq!(kinds_of(&t, &unscored, None).0, Status::Unknown);
        t.quality.min_cf_score = None;
        // Profile cutoff: only with a cutoff above 0.
        t.quality.meets_cutoff_score = true;
        assert_eq!(kinds_of(&t, &scored(40, "web", "WEBDL-1080p"), Some(50)).0, Status::Violation);
        assert_eq!(kinds_of(&t, &scored(50, "web", "WEBDL-1080p"), Some(50)).0, Status::Ok);
        assert_eq!(kinds_of(&t, &scored(0, "web", "WEBDL-1080p"), None).0, Status::Ok, "no cutoff to meet");
        assert_eq!(kinds_of(&t, &scored(0, "web", "WEBDL-1080p"), Some(0)).0, Status::Ok);
        let trace = kinds_of(&t, &scored(40, "web", "WEBDL-1080p"), Some(50)).2;
        assert_eq!((trace.cf_score, trace.cutoff_score), (Some(40), Some(50)));
        t.quality.meets_cutoff_score = false;
        // Sources: off unless asked for.
        let cam = scored(0, "cam", "CAM");
        assert_eq!(kinds_of(&t, &cam, None).0, Status::Ok);
        t.quality.reject_low_sources = Some(false);
        assert_eq!(kinds_of(&t, &cam, None).0, Status::Ok);
        t.quality.reject_low_sources = Some(true);
        for (source, name) in [
            ("cam", "CAM"),
            ("telesync", "TELESYNC"),
            ("telecine", "TELECINE"),
            ("workprint", "WORKPRINT"),
            ("dvd", "DVDSCR"),
        ] {
            let (status, kinds, trace) = kinds_of(&t, &scored(0, source, name), None);
            assert_eq!((status, kinds, trace.low_source), (Status::Violation, vec!["quality"], true), "{name}");
        }
        for (source, name) in [
            ("dvd", "DVD"),
            ("dvd", "Regional"),
            ("bluray", "Bluray-1080p"),
            ("web", "WEBRip-720p"),
            ("unknown", "Unknown"),
        ] {
            assert_eq!(kinds_of(&t, &scored(0, source, name), None).0, Status::Ok, "{name}");
        }
        // Validation and the round trip.
        t.quality.min_cf_score = Some(MAX_CF_SCORE + 1);
        assert!(t.validate().is_err());
        t.quality.min_cf_score = Some(-5);
        t.validate().unwrap();
        let json = serde_json::to_value(&t).unwrap();
        assert_eq!(json["quality"]["min_cf_score"], -5);
        assert!(json["quality"].get("meets_cutoff_score").is_none());
        let old: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "old", "accept": [{ "audio": { "any_of": ["de"] } }], "quality": { "use_arr_cutoff": true }
        }))
        .unwrap();
        assert_eq!(old.quality.reject_low_sources, None, "an old target keeps today's behaviour");
    }

    #[test]
    fn schema_validation() {
        let parse = |v: serde_json::Value| serde_json::from_value::<TargetDef>(v);
        let ok = |v: serde_json::Value| {
            let mut t = parse(v).unwrap();
            t.validate()
        };
        assert!(ok(serde_json::json!({ "name": " x ", "accept": [{ "audio": { "any_of": ["de"] } }] })).is_ok());
        assert!(ok(serde_json::json!({ "name": "", "accept": [{ "audio": { "any_of": ["de"] } }] })).is_err());
        assert!(ok(serde_json::json!({ "name": "x", "accept": [] })).is_ok(), "any language");
        assert!(ok(serde_json::json!({ "name": "x", "accept": [], "upgrade_until": 1 })).is_err());
        assert!(ok(serde_json::json!({ "name": "x", "accept": [{}] })).is_err());
        assert!(ok(serde_json::json!({ "name": "x", "accept": [{ "audio": {} }] })).is_err());
        assert!(ok(serde_json::json!({ "name": "x", "accept": [{ "audio": { "any_of": [] } }] })).is_err());
        assert!(
            ok(serde_json::json!({ "name": "x", "accept": [{ "audio": { "any_of": ["de"], "all_of": ["en"] } }] }))
                .is_err()
        );
        let many: Vec<_> = (0..17).map(|_| "de").collect();
        assert!(ok(serde_json::json!({ "name": "x", "accept": [{ "audio": { "any_of": many } }] })).is_err());
        let alts: Vec<_> = (0..9).map(|_| serde_json::json!({ "audio": { "any_of": ["de"] } })).collect();
        assert!(ok(serde_json::json!({ "name": "x", "accept": alts })).is_err());
        assert!(
            ok(serde_json::json!({ "name": "x", "accept": [{ "audio": { "any_of": ["de"] } }], "quality": { "min_resolution": 1000 } }))
                .is_err()
        );
        assert!(parse(serde_json::json!({ "name": "x", "accept": [{ "audio": { "any_of": ["klingon"] } }] })).is_err());
        assert!(parse(serde_json::json!({ "name": "x", "accept": [], "extra": 1 })).is_err());
        // Codes are stored canonically.
        let t = parse(serde_json::json!({ "name": "x", "accept": [{ "audio": { "any_of": ["ger", "$original"] } }] }))
            .unwrap();
        assert_eq!(
            serde_json::to_value(&t).unwrap()["accept"][0]["audio"]["any_of"],
            serde_json::json!(["deu", "$original"])
        );
    }

    #[test]
    fn declared_audio_fills_in_only_what_the_file_does_not_say() {
        let with = |tags: &str| FileEvidence { audio: Some(parse_track_list(tags)), ..FileEvidence::default() };
        for (tags, untagged, declared) in
            [("", true, vec!["deu"]), ("jpn/und", true, vec!["deu", "jpn"]), ("jpn", false, vec!["jpn"])]
        {
            let plain = with(tags);
            assert_eq!(plain.untagged_audio(), untagged, "{tags}");
            let mut f = plain.clone();
            f.declare_audio(Some(lang("deu")));
            f.declare_audio(Some(lang("deu")));
            assert_eq!(f.audio_langs(), declared.iter().map(|l| lang(l)).collect::<Vec<_>>(), "{tags}");
            assert_eq!(f.untagged_audio(), untagged, "still offered for a change");
            let stored: FileEvidence = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
            assert_eq!(stored, f);
            f.declare_audio(None);
            assert_eq!(f, plain, "undone");
        }
        let mut unread = FileEvidence::default();
        unread.declare_audio(Some(lang("deu")));
        assert_eq!(unread.audio, None, "without mediaInfo nothing is known, so nothing is filled in");
    }

    #[test]
    fn audio_langs_resolves_original() {
        let t = spec_target();
        assert_eq!(t.audio_langs(Some(lang("jpn"))), [lang("deu"), lang("jpn")]);
        assert_eq!(t.audio_langs(None), [lang("deu")]);
        assert!(t.wants_external_subs());
    }

    #[test]
    fn upgrade_until_keeps_hunting_past_a_fallback_alternative() {
        let mut t = spec_target();
        t.upgrade_until = Some(1);
        t.validate().unwrap();

        // Passes only alternative 2 (original audio + German subs): kept, but
        // still an audio violation, since alternative 1 wants German audio.
        let mut f = file("jpn");
        f.embedded_subs = Some(parse_track_list("ger"));
        let r = eval(&t, Some(&f), "jpn", true);
        assert_eq!(summary(&r), (Status::Violation, vec!["audio"], false));
        assert_eq!(r.trace.accept, Some(Tri::Pass));
        assert_eq!(r.trace.preferred, Some(Tri::Fail));
        assert_eq!(r.trace.upgrade_until, Some(1));
        // Without the setting the same file is ok and the trace stays as before.
        let plain = eval(&spec_target(), Some(&f), "jpn", true);
        assert_eq!(summary(&plain), (Status::Ok, vec![], false));
        assert_eq!(plain.trace.preferred, None);

        // Passing alternative 1 is ok.
        assert_eq!(summary(&eval(&t, Some(&file("ger/eng")), "eng", true)), (Status::Ok, vec![], false));
        // Unknown on alternative 1 stays unknown, even when a later one passes.
        let mut subs_later: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "subs later",
            "accept": [{ "audio": { "any_of": ["deu"] } }, { "subtitles": { "any_of": ["deu"] } }],
            "upgrade_until": 1
        }))
        .unwrap();
        subs_later.validate().unwrap();
        let mut f = file("und");
        f.embedded_subs = Some(parse_track_list("ger"));
        let r = eval(&subs_later, Some(&f), "eng", true);
        assert_eq!(
            (r.status, r.trace.accept, r.trace.preferred),
            (Status::Unknown, Some(Tri::Pass), Some(Tri::Unknown))
        );
        // The violation kind follows the preferred alternatives only: German
        // audio without subtitles is fine for alternative 1 here.
        let mut subs_first: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "subs first",
            "accept": [{ "audio": { "any_of": ["$original"] }, "subtitles": { "any_of": ["deu"] } },
                       { "audio": { "any_of": ["$original"] } }],
            "upgrade_until": 1
        }))
        .unwrap();
        subs_first.validate().unwrap();
        assert_eq!(
            summary(&eval(&subs_first, Some(&file("eng")), "eng", true)),
            (Status::Violation, vec!["subtitle"], false)
        );
        assert_eq!(subs_first.preferred_audio_langs(Some(lang("eng"))), [lang("eng")]);
        assert_eq!(t.preferred_audio_langs(Some(lang("jpn"))), [lang("deu")]);
    }

    #[test]
    fn preferred_audio_sets_keep_the_order_and_drop_original() {
        let mut t: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "dual first",
            "accept": [{ "audio": { "all_of": ["deu", "eng"] } }, { "audio": { "any_of": ["deu", "$original"] } },
                       { "audio": { "any_of": ["$original"] } }, { "audio": { "any_of": ["eng"] } }],
            "upgrade_until": 3
        }))
        .unwrap();
        t.validate().unwrap();
        assert_eq!(
            t.preferred_audio_sets(),
            [
                AudioSet { all: true, langs: vec![lang("deu"), lang("eng")] },
                AudioSet { all: false, langs: vec![lang("deu")] },
            ],
            "alternative 3 holds only $original, alternative 4 is past upgrade_until"
        );
    }

    #[test]
    fn upgrade_until_must_name_an_alternative() {
        let check = |n: serde_json::Value| {
            let mut t: TargetDef = serde_json::from_value(serde_json::json!({
                "name": "x", "accept": [{ "audio": { "any_of": ["de"] } }, { "audio": { "any_of": ["en"] } }],
                "upgrade_until": n
            }))
            .map_err(|_| "parse")?;
            t.validate()
        };
        assert!(check(serde_json::json!(1)).is_ok());
        assert!(check(serde_json::json!(2)).is_ok());
        assert!(check(serde_json::json!(0)).is_err());
        assert!(check(serde_json::json!(3)).is_err());
        assert!(check(serde_json::json!(-1)).is_err());
        assert!(check(serde_json::json!(256)).is_err());
        assert!(check(serde_json::json!("1")).is_err());
        assert!(check(serde_json::Value::Null).is_ok(), "null clears the setting");
    }
}
