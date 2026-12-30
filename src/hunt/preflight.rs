//! Fixability preflight (SPEC §6.2): would the *arr grab *and import* a
//! release that fixes the finding? If not, the finding is `blocked` and no
//! indexer hits are spent on it.

use std::collections::HashMap;

use serde::Serialize;
use utoipa::ToSchema;

use super::sync::Meta;
use crate::arr::models::{LANGUAGE_ANY, LANGUAGE_ORIGINAL, QualityProfile};
use crate::lang::Lang;
use crate::rules::{FileEvidence, Finding, Status, TargetDef, kinds};

pub const UPGRADES_DISABLED: &str = "upgrades_disabled";
pub const PROFILE_IGNORES_LANGUAGE: &str = "profile_ignores_language";
pub const CUTOFF_BELOW_TARGET: &str = "cutoff_below_target";
pub const EXTRAS_NOT_IMPORTED: &str = "extras_not_imported";
/// "Analyse video files" is off in the *arr: files never get mediaInfo, so their languages stay
/// unknown and a rescan cannot help (warning only).
pub const MEDIA_INFO_OFF: &str = "media_info_off";

/// Whether the *arr's media management says it does not analyse video files.
pub fn media_info_off(media: Option<&crate::arr::models::MediaManagement>) -> bool {
    media.and_then(|m| m.enable_media_info) == Some(false)
}
/// The item's file is a PROPER or REPACK and the *arr prefers those: it refuses every first
/// release of the same quality, so the wanted language only gets in with a release marked the
/// same, or of a better quality (item warning).
pub const FILE_REVISION: &str = "file_revision";
/// The instance has such items (instance warning; the report counts them).
pub const PROPERS_PREFERRED: &str = "propers_preferred";

/// How many items of an instance have an audio violation and a file its *arr holds above every
/// first release of the same quality. 0 when the *arr does not prefer revisions, or does not say.
pub async fn held_by_revision(db: &sqlx::SqlitePool, instance_id: i64) -> Result<i64, sqlx::Error> {
    let prefers = crate::db::library::get_cache(db, instance_id)
        .await?
        .and_then(|c| serde_json::from_str::<crate::arr::models::MediaManagement>(&c.media_mgmt_json).ok())
        .and_then(|m| m.prefers_revisions());
    if prefers != Some(true) {
        return Ok(0);
    }
    crate::db::items::revised_audio_violations(db, instance_id).await
}
pub const PROFILE_LANGUAGE_REJECTS: &str = "profile_language_rejects";
pub const NO_DUB: &str = "no_dub";
/// A release in the wanted language was seen, but the item's own profile refuses every one
/// (docs/specs/dub-availability.md §4.1), by the release filter's rule.
pub const DUB_REFUSED_QUALITY: &str = "dub_refused_quality";
pub const DUB_REFUSED_SCORE: &str = "dub_refused_score";
pub const DUB_REFUSED_UPGRADE: &str = "dub_refused_upgrade";

/// Every reason a finding can be `blocked` for, as the `blocked_reason` filter takes them.
pub const BLOCKED_REASONS: &[&str] = &[
    UPGRADES_DISABLED,
    PROFILE_IGNORES_LANGUAGE,
    CUTOFF_BELOW_TARGET,
    PROFILE_LANGUAGE_REJECTS,
    NO_DUB,
    DUB_REFUSED_QUALITY,
    DUB_REFUSED_SCORE,
    DUB_REFUSED_UPGRADE,
];

/// The blocked reason for a dub the profile refuses, by the release filter's rule.
pub fn dub_refused(rule: &str) -> Option<&'static str> {
    match rule {
        "quality_not_allowed" => Some(DUB_REFUSED_QUALITY),
        "below_min_format_score" => Some(DUB_REFUSED_SCORE),
        "not_an_upgrade" => Some(DUB_REFUSED_UPGRADE),
        _ => None,
    }
}

/// What to change in the *arr so a blocked finding becomes fixable.
pub fn fix_text(reason: &str) -> &'static str {
    match reason {
        UPGRADES_DISABLED => "Enable \"Upgrades Allowed\" in the item's quality profile.",
        PROFILE_IGNORES_LANGUAGE => {
            "Add a custom format with a Language condition for the wanted language, give it a positive score in \
             the item's quality profile, and raise \"Upgrade Until Custom Format Score\" above the file's score."
        }
        CUTOFF_BELOW_TARGET => "Raise the quality profile's cutoff to at least the target's minimum resolution.",
        PROFILE_LANGUAGE_REJECTS => {
            "Set the quality profile's Language to Any: it rejects releases in the wanted language for this item."
        }
        NO_DUB => {
            "No release in a language the target wants has turned up for this. A release in any feed ends this at \
             once, and predatarr looks again later. If you know better, say so on the title's page."
        }
        DUB_REFUSED_QUALITY => {
            "A release in the wanted language exists, but your quality profile rejects it: its quality is not \
             allowed. Allow that quality in the item's profile to have it grabbed; predatarr hunts the item again \
             as soon as a release the profile can take turns up."
        }
        DUB_REFUSED_SCORE => {
            "A release in the wanted language exists, but your quality profile rejects it: its custom-format score \
             stays below the profile's minimum. Lower \"Minimum Custom Format Score\" or score its formats higher; \
             predatarr hunts the item again as soon as a release the profile can take turns up."
        }
        DUB_REFUSED_UPGRADE => {
            "A release in the wanted language exists, but your quality profile does not count it as an upgrade over \
             the file (quality or custom-format score). Score the language's custom format higher; predatarr hunts \
             the item again as soon as a release the profile can take turns up."
        }
        EXTRAS_NOT_IMPORTED => {
            "Turn on \"Import Extra Files\" in Media Management and list your subtitle extensions (e.g. srt)."
        }
        MEDIA_INFO_OFF => {
            "Turn on \"Analyse video files\" in Settings → Media Management (shown with Show Advanced), then rescan \
             the library: without it the *arr reads no audio or subtitle languages, so files stay unknown and \
             rescans cannot help."
        }
        _ => "See the instance's preflight matrix.",
    }
}

pub struct Preflight {
    loaded: bool,
    profiles: HashMap<i64, QualityProfile>,
    /// Custom format id → *arr language ids it positively matches.
    format_langs: HashMap<i64, Vec<i64>>,
    format_names: HashMap<i64, String>,
    /// predatarr language → *arr language ids with that meaning.
    lang_ids: HashMap<Lang, Vec<i64>>,
    /// *arr language id → predatarr language.
    arr_langs: HashMap<i64, Lang>,
    extras_ok: bool,
    /// The *arr does not analyse video files ([`MEDIA_INFO_OFF`]).
    media_info_off: bool,
    /// The *arr holds a PROPER or REPACK above a first release of the same quality.
    prefers_revisions: bool,
    /// The items it keeps waiting ([`held_by_revision`]), when the caller counted them.
    held_by_revision: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PreflightRow {
    pub profile_id: i64,
    pub profile_name: String,
    /// Items on this profile.
    pub items: i64,
    pub language: String,
    pub language_name: String,
    pub upgrade_allowed: bool,
    /// Custom formats in the profile that score this language above 0.
    pub language_formats: Vec<String>,
    pub cutoff_format_score: i64,
    pub ok: bool,
    pub reason: Option<String>,
    /// What to change in the *arr to fix this row.
    pub fix: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PreflightReport {
    /// False until the first successful sync.
    pub loaded: bool,
    pub rows: Vec<PreflightRow>,
    /// Instance-level warnings, e.g. `extras_not_imported`.
    pub warnings: Vec<String>,
    /// Items with an audio violation whose file is a PROPER or REPACK the *arr will not replace
    /// with a first release of the same quality (the warning `propers_preferred` when above 0).
    pub held_by_revision: i64,
}

impl Preflight {
    pub fn new(meta: &Meta) -> Self {
        let mut lang_ids: HashMap<Lang, Vec<i64>> = HashMap::new();
        let mut arr_langs = HashMap::new();
        for l in &meta.languages {
            if let Some(lang) = Lang::parse(&l.name) {
                lang_ids.entry(lang).or_default().push(l.id);
                arr_langs.insert(l.id, lang);
            }
        }
        let extras_ok = meta.media.as_ref().is_some_and(|m| {
            m.import_extra_files
                && m.extra_file_extensions
                    .split(',')
                    .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
                    .any(|e| crate::lang::SUBTITLE_EXTENSIONS.contains(&e.as_str()))
        });
        Self {
            loaded: meta.media.is_some(),
            profiles: meta.profiles.iter().map(|p| (p.id, p.clone())).collect(),
            format_langs: meta.custom_formats.iter().map(|c| (c.id, c.language_ids())).collect(),
            format_names: meta.custom_formats.iter().map(|c| (c.id, c.name.clone())).collect(),
            lang_ids,
            arr_langs,
            extras_ok,
            media_info_off: media_info_off(meta.media.as_ref()),
            prefers_revisions: meta.media.as_ref().and_then(|m| m.prefers_revisions()) == Some(true),
            held_by_revision: 0,
        }
    }

    /// With the count of [`held_by_revision`], for the report.
    pub fn with_held_by_revision(mut self, items: i64) -> Self {
        self.held_by_revision = items;
        self
    }

    /// Sonarr subtitles come from folder listings, so its extra-file import
    /// setting doesn't matter; only Radarr reads imported extra files.
    pub fn for_kind(mut self, kind: &str) -> Self {
        if crate::arr::ArrKind::parse(kind).is_some_and(|k| !k.movies()) {
            self.extras_ok = true;
        }
        self
    }

    /// The profile's `cutoffFormatScore`, when it has one above 0.
    pub fn cutoff_score(&self, profile_id: Option<i64>) -> Option<i64> {
        profile_id.and_then(|id| self.profiles.get(&id)).map(|p| p.cutoff_format_score).filter(|c| *c > 0)
    }

    /// Every profile's cutoff score above 0, by profile id.
    pub fn cutoff_scores(&self) -> HashMap<i64, i64> {
        self.profiles
            .iter()
            .filter(|(_, p)| p.cutoff_format_score > 0)
            .map(|(id, p)| (*id, p.cutoff_format_score))
            .collect()
    }

    /// Custom formats in `p` with score > 0 that match `lang`.
    fn language_formats(&self, p: &QualityProfile, lang: Lang) -> Vec<String> {
        let Some(ids) = self.lang_ids.get(&lang) else { return vec![] };
        p.format_items
            .iter()
            .filter(|fi| fi.score > 0)
            .filter(|fi| self.format_langs.get(&fi.format).is_some_and(|ls| ls.iter().any(|l| ids.contains(l))))
            .map(|fi| self.format_names.get(&fi.format).cloned().unwrap_or_else(|| fi.name.clone()))
            .collect()
    }

    /// Would a release in `lang` be taken as an upgrade over `file`?
    fn language_fixable(&self, p: &QualityProfile, lang: Lang, file: Option<&FileEvidence>) -> bool {
        // The *arr stops upgrading on custom formats once the file reaches
        // cutoffFormatScore (unless the quality cutoff isn't met either).
        let below_cutoff = file.is_none_or(|f| f.cf_score < p.cutoff_format_score || f.cutoff_not_met);
        below_cutoff && !self.language_formats(p, lang).is_empty()
    }

    /// Does Radarr's profile language reject every release in the `wanted` languages for an item
    /// originally in `original`? *Any* never does; *Original* does when the item's original
    /// language is not wanted (an unknown one is given the benefit of the doubt).
    pub fn language_rejects(&self, p: &QualityProfile, wanted: &[Lang], original: Option<Lang>) -> bool {
        match p.language.as_ref().map(|l| l.id) {
            None | Some(LANGUAGE_ANY) => false,
            Some(LANGUAGE_ORIGINAL) => original.is_some_and(|o| !wanted.contains(&o)),
            Some(id) => self.arr_langs.get(&id).is_some_and(|l| !wanted.contains(l)),
        }
    }

    /// The blocked reason for a violation, or `None` if a search can help.
    pub fn blocked(
        &self,
        finding: &Finding,
        profile_id: Option<i64>,
        target: &TargetDef,
        original: Option<Lang>,
        file: Option<&FileEvidence>,
    ) -> Option<&'static str> {
        if !self.loaded || finding.status != Status::Violation {
            return None;
        }
        let p = self.profiles.get(&profile_id?)?;
        if !p.upgrade_allowed {
            return Some(UPGRADES_DISABLED);
        }
        let mut first_reason = None;
        let mut fixable = false;
        if finding.kinds & kinds::QUALITY != 0 {
            let res = file.map_or(0, |f| f.quality.resolution);
            let min_unreachable = target
                .quality
                .min_resolution
                .is_some_and(|min| res < min && p.cutoff_resolution().is_some_and(|cutoff| cutoff < min));
            let cutoff_part = file.is_some_and(|f| f.cutoff_not_met);
            if min_unreachable && !cutoff_part {
                first_reason.get_or_insert(CUTOFF_BELOW_TARGET);
            } else {
                fixable = true;
            }
        }
        if finding.kinds & kinds::AUDIO != 0 {
            let wanted = target.preferred_audio_langs(original);
            if !wanted.is_empty() && self.language_rejects(p, &wanted, original) {
                first_reason = Some(PROFILE_LANGUAGE_REJECTS);
            } else if wanted.into_iter().any(|l| self.language_fixable(p, l, file)) {
                fixable = true;
            } else {
                first_reason = Some(PROFILE_IGNORES_LANGUAGE);
            }
        }
        if finding.kinds & kinds::SUBTITLE != 0 {
            // Reported by default; a search re-downloads the whole file.
            fixable = true;
        }
        if fixable { None } else { first_reason }
    }

    /// Whether the *arr does not analyse video files.
    pub fn media_info_off(&self) -> bool {
        self.media_info_off
    }

    pub fn warnings(&self, target: &TargetDef, finding_kinds: u8, file: Option<&FileEvidence>) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.loaded && !self.extras_ok && finding_kinds & kinds::SUBTITLE != 0 && target.wants_external_subs() {
            out.push(EXTRAS_NOT_IMPORTED);
        }
        // Another audio needs another release, and the *arr holds this file above first releases.
        if self.prefers_revisions && finding_kinds & kinds::AUDIO != 0 && file.is_some_and(|f| f.revised) {
            out.push(FILE_REVISION);
        }
        out
    }

    /// The profile × language matrix shown on the Instances page.
    pub fn report(&self, langs: &[Lang], profile_items: &HashMap<i64, i64>, wants_external: bool) -> PreflightReport {
        let mut rows = Vec::new();
        let mut profiles: Vec<&QualityProfile> =
            self.profiles.values().filter(|p| profile_items.get(&p.id).copied().unwrap_or(0) > 0).collect();
        profiles.sort_by(|a, b| a.name.cmp(&b.name));
        for p in profiles {
            for &lang in langs {
                let formats = self.language_formats(p, lang);
                let language = p.language.as_ref().map(|l| l.id);
                let rejects = match language {
                    None | Some(LANGUAGE_ANY) => false,
                    // Original rejects the language for every item originally in another one.
                    Some(LANGUAGE_ORIGINAL) => true,
                    Some(id) => self.arr_langs.get(&id) != Some(&lang),
                };
                let (ok, reason, fix) = if rejects {
                    let named = p.language.as_ref().map(|l| l.name.as_str()).unwrap_or("");
                    (
                        false,
                        Some(PROFILE_LANGUAGE_REJECTS),
                        Some(format!(
                            "The {} profile's Language is {named}, so Radarr rejects {} releases{}. Set it to Any.",
                            p.name,
                            lang.name(),
                            if language == Some(LANGUAGE_ORIGINAL) {
                                " of items originally in another language"
                            } else {
                                ""
                            },
                        )),
                    )
                } else if !p.upgrade_allowed {
                    (
                        false,
                        Some(UPGRADES_DISABLED),
                        Some(format!("Enable \"Upgrades Allowed\" in the {} profile.", p.name)),
                    )
                } else if formats.is_empty() {
                    (
                        false,
                        Some(PROFILE_IGNORES_LANGUAGE),
                        Some(format!(
                            "Add a custom format with a Language condition for {}, score it above 0 in the {} profile, \
                             and set \"Upgrade Until Custom Format Score\" above that score.",
                            lang.name(),
                            p.name
                        )),
                    )
                } else if p.cutoff_format_score <= 0 {
                    (
                        false,
                        Some(PROFILE_IGNORES_LANGUAGE),
                        Some(format!(
                            "Raise \"Upgrade Until Custom Format Score\" in the {} profile above 0 so {} releases \
                             count as upgrades.",
                            p.name,
                            lang.name()
                        )),
                    )
                } else {
                    (true, None, None)
                };
                rows.push(PreflightRow {
                    profile_id: p.id,
                    profile_name: p.name.clone(),
                    items: profile_items.get(&p.id).copied().unwrap_or(0),
                    language: lang.to_string(),
                    language_name: lang.name().to_owned(),
                    upgrade_allowed: p.upgrade_allowed,
                    language_formats: formats,
                    cutoff_format_score: p.cutoff_format_score,
                    ok,
                    reason: reason.map(str::to_owned),
                    fix,
                });
            }
        }
        let mut warnings = Vec::new();
        if self.loaded && wants_external && !self.extras_ok {
            warnings.push(EXTRAS_NOT_IMPORTED.to_owned());
        }
        if self.loaded && self.media_info_off {
            warnings.push(MEDIA_INFO_OFF.to_owned());
        }
        let held_by_revision = if self.prefers_revisions { self.held_by_revision } else { 0 };
        if held_by_revision > 0 {
            warnings.push(PROPERS_PREFERRED.to_owned());
        }
        PreflightReport { loaded: self.loaded, rows, warnings, held_by_revision }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arr::models::{CustomFormat, LanguageRef, MediaManagement};
    use crate::lang::parse_track_list;
    use crate::rules::{Facts, Policy, QualityInfo, evaluate};

    fn meta(upgrade: bool, score: i64, cutoff_score: i64, import_extras: bool) -> Meta {
        let profile: QualityProfile = serde_json::from_value(serde_json::json!({
            "id": 1, "name": "HD-1080p", "upgradeAllowed": upgrade, "cutoff": 7, "cutoffFormatScore": cutoff_score,
            "items": [{"quality": {"id": 7, "name": "Bluray-1080p", "resolution": 1080}, "items": [], "allowed": true}],
            "formatItems": [{"format": 9, "name": "German", "score": score}]
        }))
        .unwrap();
        let cf: CustomFormat = serde_json::from_value(serde_json::json!({
            "id": 9, "name": "German DL",
            "specifications": [{"implementation": "LanguageSpecification", "negate": false, "fields": [{"name": "value", "value": 4}]}]
        }))
        .unwrap();
        Meta {
            languages: vec![
                LanguageRef { id: 4, name: "German".into() },
                LanguageRef { id: 1, name: "English".into() },
            ],
            profiles: vec![profile],
            custom_formats: vec![cf],
            tags: vec![],
            media: Some(MediaManagement {
                import_extra_files: import_extras,
                extra_file_extensions: "srt,nfo".into(),
                enable_media_info: None,
                rescan_after_refresh: None,
                download_propers_and_repacks: None,
            }),
        }
    }

    fn target(min_res: Option<u32>) -> TargetDef {
        serde_json::from_value(serde_json::json!({
            "name": "t", "accept": [{ "audio": { "any_of": ["deu"] } }],
            "quality": { "use_arr_cutoff": true, "min_resolution": min_res }
        }))
        .unwrap()
    }

    fn violation(t: &TargetDef, audio: &str, cutoff_not_met: bool, res: u32) -> (Finding, FileEvidence) {
        let f = FileEvidence {
            audio: Some(parse_track_list(audio)),
            embedded_subs: Some(vec![]),
            external_subs: Some(vec![]),
            quality: QualityInfo { name: "x".into(), resolution: res, source: "x".into() },
            cutoff_not_met,
            ..FileEvidence::default()
        };
        let facts = Facts { monitored: true, available: true, original: None, file: Some(&f), ..Facts::default() };
        (evaluate(Some(t), &facts, Policy { monitored_only: true, skip_unreleased: true }), f)
    }

    #[test]
    fn language_violation_needs_a_scoring_language_format() {
        let t = target(None);
        let (finding, file) = violation(&t, "eng", false, 1080);
        assert_eq!(finding.status, Status::Violation);
        let ok = Preflight::new(&meta(true, 100, 200, true));
        assert_eq!(ok.blocked(&finding, Some(1), &t, None, Some(&file)), None);
        let zero = Preflight::new(&meta(true, 0, 200, true));
        assert_eq!(zero.blocked(&finding, Some(1), &t, None, Some(&file)), Some(PROFILE_IGNORES_LANGUAGE));
        let reached = Preflight::new(&meta(true, 100, 0, true));
        assert_eq!(reached.blocked(&finding, Some(1), &t, None, Some(&file)), Some(PROFILE_IGNORES_LANGUAGE));
        let frozen = Preflight::new(&meta(false, 100, 200, true));
        assert_eq!(frozen.blocked(&finding, Some(1), &t, None, Some(&file)), Some(UPGRADES_DISABLED));
        // Unknown profile or no metadata yet: never blocked.
        assert_eq!(ok.blocked(&finding, Some(99), &t, None, Some(&file)), None);
        let empty = Meta { languages: vec![], profiles: vec![], custom_formats: vec![], tags: vec![], media: None };
        assert_eq!(Preflight::new(&empty).blocked(&finding, Some(1), &t, None, Some(&file)), None);
    }

    #[test]
    fn radarrs_profile_language_can_reject_the_wanted_one() {
        let t = target(None);
        let (finding, file) = violation(&t, "eng", false, 1080);
        let with = |language: serde_json::Value| {
            let mut m = meta(true, 100, 200, true);
            m.profiles[0].language = serde_json::from_value(language).ok();
            Preflight::new(&m)
        };
        let deu = Lang::parse("deu");
        let eng = Lang::parse("eng");
        // Any, or no language (Sonarr): scored formats decide, as before.
        assert_eq!(
            with(serde_json::json!({"id": -1, "name": "Any"})).blocked(&finding, Some(1), &t, eng, Some(&file)),
            None
        );
        assert_eq!(with(serde_json::Value::Null).blocked(&finding, Some(1), &t, eng, Some(&file)), None);
        // Original: a German release of an English film is rejected; of a German film it is not.
        let original = with(serde_json::json!({"id": -2, "name": "Original"}));
        assert_eq!(original.blocked(&finding, Some(1), &t, eng, Some(&file)), Some(PROFILE_LANGUAGE_REJECTS));
        assert_eq!(original.blocked(&finding, Some(1), &t, deu, Some(&file)), None);
        assert_eq!(original.blocked(&finding, Some(1), &t, None, Some(&file)), None, "unknown original: not blocked");
        // A fixed language other than the wanted one.
        let english = with(serde_json::json!({"id": 1, "name": "English"}));
        assert_eq!(english.blocked(&finding, Some(1), &t, eng, Some(&file)), Some(PROFILE_LANGUAGE_REJECTS));
        assert_eq!(
            with(serde_json::json!({"id": 4, "name": "German"})).blocked(&finding, Some(1), &t, eng, Some(&file)),
            None
        );
        let report = english.report(&[deu.unwrap()], &HashMap::from([(1, 3)]), false);
        assert_eq!(report.rows[0].reason.as_deref(), Some(PROFILE_LANGUAGE_REJECTS));
        assert!(report.rows[0].fix.as_deref().unwrap().contains("Set it to Any"));
    }

    #[test]
    fn resolution_above_the_cutoff_is_unreachable() {
        let t = target(Some(2160));
        let (finding, file) = violation(&t, "ger", false, 1080);
        assert_eq!(kinds::names(finding.kinds), ["quality"]);
        let p = Preflight::new(&meta(true, 100, 200, true));
        assert_eq!(p.blocked(&finding, Some(1), &t, None, Some(&file)), Some(CUTOFF_BELOW_TARGET));
        // But a cutoff the *arr itself says is unmet is still worth a search.
        let (finding, file) = violation(&t, "ger", true, 1080);
        assert_eq!(p.blocked(&finding, Some(1), &t, None, Some(&file)), None);
    }

    #[test]
    fn a_proper_file_the_arr_prefers_is_a_warning_on_the_item_and_the_instance() {
        let t = serde_json::from_value::<TargetDef>(serde_json::json!({
            "name": "t", "accept": [{ "audio": { "any_of": ["deu"] } }]
        }))
        .unwrap();
        let with = |propers: Option<&str>| {
            let mut m = meta(true, 100, 200, true);
            m.media.as_mut().unwrap().download_propers_and_repacks = propers.map(str::to_owned);
            Preflight::new(&m)
        };
        let (finding, first) = violation(&t, "eng", false, 1080);
        assert_eq!(finding.kinds, kinds::AUDIO);
        let proper = FileEvidence { revised: true, ..first.clone() };
        for prefers in ["preferAndUpgrade", "doNotUpgrade"] {
            let p = with(Some(prefers));
            assert_eq!(p.warnings(&t, kinds::AUDIO, Some(&proper)), [FILE_REVISION], "{prefers}");
            assert!(p.warnings(&t, kinds::AUDIO, Some(&first)).is_empty(), "a first release is replaced by score");
            assert!(p.warnings(&t, kinds::SUBTITLE, Some(&proper)).is_empty(), "no other release is needed");
            assert!(p.warnings(&t, kinds::AUDIO, None).is_empty());
        }
        // "Do not Prefer", or an *arr that does not say: no warning.
        assert!(with(Some("doNotPrefer")).warnings(&t, kinds::AUDIO, Some(&proper)).is_empty());
        assert!(with(None).warnings(&t, kinds::AUDIO, Some(&proper)).is_empty());

        // The instance: only with items it holds back, and only while it prefers revisions.
        let report = |p: Preflight| p.report(&[], &HashMap::new(), false);
        let held = report(with(Some("preferAndUpgrade")).with_held_by_revision(3));
        assert_eq!((held.warnings, held.held_by_revision), (vec![PROPERS_PREFERRED.to_owned()], 3));
        let none = report(with(Some("preferAndUpgrade")));
        assert!(none.warnings.is_empty() && none.held_by_revision == 0);
        let off = report(with(Some("doNotPrefer")).with_held_by_revision(3));
        assert!(off.warnings.is_empty() && off.held_by_revision == 0);
    }

    #[test]
    fn extras_warning_and_matrix() {
        let t = serde_json::from_value::<TargetDef>(serde_json::json!({
            "name": "t", "accept": [{ "audio": { "any_of": ["deu"] } }, { "subtitles": { "any_of": ["deu"] } }]
        }))
        .unwrap();
        let (finding, _) = violation(&t, "ger", false, 1080);
        assert!(Preflight::new(&meta(true, 100, 200, false)).warnings(&t, finding.kinds, None).is_empty());
        let sub_kinds = kinds::SUBTITLE;
        assert_eq!(Preflight::new(&meta(true, 100, 200, false)).warnings(&t, sub_kinds, None), [EXTRAS_NOT_IMPORTED]);
        assert!(Preflight::new(&meta(true, 100, 200, true)).warnings(&t, sub_kinds, None).is_empty());

        let p = Preflight::new(&meta(true, 0, 200, false));
        let report = p.report(&[Lang::parse("deu").unwrap()], &HashMap::from([(1, 12)]), true);
        assert_eq!(report.rows.len(), 1);
        assert!(!report.rows[0].ok);
        assert!(report.rows[0].fix.as_deref().unwrap().contains("German"));
        assert_eq!(report.warnings, [EXTRAS_NOT_IMPORTED]);
        // Profiles with no items are left out.
        assert!(p.report(&[Lang::parse("deu").unwrap()], &HashMap::new(), false).rows.is_empty());
    }

    #[test]
    fn analysis_off_in_the_arr_is_reported_with_its_fix() {
        // As Radarr and Sonarr answer `GET /api/v3/config/mediamanagement` (fields trimmed).
        let read = |json: serde_json::Value| serde_json::from_value::<MediaManagement>(json).unwrap();
        let off = read(serde_json::json!({ "importExtraFiles": true, "extraFileExtensions": "srt",
                                           "enableMediaInfo": false, "rescanAfterRefresh": "always" }));
        let on = read(serde_json::json!({ "enableMediaInfo": true }));
        let unsaid = read(serde_json::json!({}));
        assert!(media_info_off(Some(&off)));
        assert!(!media_info_off(Some(&on)) && !media_info_off(Some(&unsaid)) && !media_info_off(None));

        let mut m = meta(true, 100, 200, true);
        m.media = Some(off);
        let p = Preflight::new(&m);
        assert!(p.media_info_off());
        let report = p.report(&[Lang::parse("deu").unwrap()], &HashMap::from([(1, 1)]), false);
        assert_eq!(report.warnings, [MEDIA_INFO_OFF]);
        assert!(fix_text(MEDIA_INFO_OFF).contains("Analyse video files"));
        let report = Preflight::new(&meta(true, 100, 200, true)).report(&[], &HashMap::new(), false);
        assert!(report.warnings.is_empty());
    }
}
