//! Is a finished download better than the file an item has now? Pure: no I/O.
//!
//! "Better" is judged against the item's target (SPEC §4), and only from facts
//! predatarr can see. The *arr's own upgrade rules (profile, cutoff, custom-format
//! scores) never make a download better; they only keep it from being removed
//! (`Verdict::arr_upgrade`). A download has
//! no mediaInfo and no subtitles yet, so its audio counts only through the
//! languages in its release name, and anything it can't show stays unknown.
//! Unknown never counts as better.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::arr::models::QualityProfile;
use crate::lang::Lang;
use crate::rules::{self, Facts, FileEvidence, Policy, QualityInfo, TargetDef, Tri, UndeterminedAudio, kinds};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Verified: importing it improves the item and loses nothing.
    Better,
    /// Verified: importing it would not help, or would lose something.
    NotBetter,
    /// Not enough facts either way.
    Unverifiable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Verdict {
    pub decision: Decision,
    /// What improves: `fills_missing`, `audio_language`, `subtitles`,
    /// `preferred_alternative`, `quality`.
    pub improves: Vec<String>,
    /// Why it is not better: `current_meets_target`, `current_unverified`,
    /// `loses_language`, `lower_quality`, `quality_not_allowed`,
    /// `lower_custom_format_score`, `known_violation`, `language_unverified`,
    /// `no_improvement`.
    pub blocks: Vec<String>,
    /// The language match relied on the release name, not on a track.
    pub inferred: bool,
    /// The *arr's own rules (upgrades allowed, cutoff not met, quality order, custom-format
    /// score and `minUpgradeFormatScore`) call it an upgrade and nothing wanted is lost. The
    /// decision stays `not_better` (predatarr never imports on this alone), but the download
    /// is not removed as "no upgrade".
    #[serde(default)]
    pub arr_upgrade: bool,
}

/// What the verdict is judged against.
pub struct Subject<'a> {
    pub target: &'a TargetDef,
    pub original: Option<Lang>,
    pub profile: Option<&'a QualityProfile>,
}

const POLICY: Policy = Policy { monitored_only: false, skip_unreleased: false };

fn evaluate(target: &TargetDef, original: Option<Lang>, file: &FileEvidence) -> rules::Finding {
    let facts = Facts { monitored: true, available: true, original, file: Some(file), ..Facts::default() };
    rules::evaluate(Some(target), &facts, POLICY)
}

/// Whether a file with this audio surely fails what `target` accepts. What it lacks of subtitles is
/// unknown, so a target they could still satisfy is not failed.
pub fn lacks_audio(target: &TargetDef, original: Option<Lang>, file: &FileEvidence) -> bool {
    let target =
        TargetDef { undetermined_audio: UndeterminedAudio::Unknown, undetermined_subtitles: None, ..target.clone() };
    evaluate(&target, original, file).trace.accept == Some(Tri::Fail)
}

/// Compare two qualities: by position in the item's quality profile when both
/// are listed there, else by resolution when both are known.
fn compare_quality(profile: Option<&QualityProfile>, cur: &QualityInfo, cand: &QualityInfo) -> Option<Ordering> {
    if let Some(p) = profile
        && let (Some((a, _)), Some((b, _))) = (p.place(&cur.name), p.place(&cand.name))
    {
        return Some(b.cmp(&a));
    }
    (cur.resolution > 0 && cand.resolution > 0).then(|| cand.resolution.cmp(&cur.resolution))
}

/// Would the *arr itself upgrade `cur` to `cand`? Its rules, in its order: the profile must allow
/// upgrades; the file must still be short of the cutoff (quality below the cutoff quality, or
/// custom-format score below `cutoffFormatScore`); a better quality wins, a worse one never
/// does; at equal quality the score must rise by at least `minUpgradeFormatScore`.
fn arr_upgrade(profile: Option<&QualityProfile>, cur: &FileEvidence, cand: &FileEvidence) -> bool {
    let Some(p) = profile else { return false };
    if !p.upgrade_allowed || !(cur.cutoff_not_met || cur.cf_score < p.cutoff_format_score) {
        return false;
    }
    match compare_quality(Some(p), &cur.quality, &cand.quality) {
        Some(Ordering::Greater) => true,
        Some(Ordering::Less) => false,
        Some(Ordering::Equal) => {
            cand.cf_score > cur.cf_score && cand.cf_score - cur.cf_score >= p.min_upgrade_format_score
        }
        None => {
            cur.quality.name == cand.quality.name
                && cand.cf_score > cur.cf_score
                && cand.cf_score - cur.cf_score >= p.min_upgrade_format_score
        }
    }
}

/// Judge `candidate` against `current` (`None`: the item has no file).
pub fn verify(subject: &Subject<'_>, current: Option<&FileEvidence>, candidate: &FileEvidence) -> Verdict {
    // A download shows no mediaInfo, so an "assume original" guess about its
    // undetermined tracks would pass anything; only release languages count.
    let mut cand_target = subject.target.clone();
    cand_target.undetermined_audio = UndeterminedAudio::Unknown;
    // Nor does it list its subtitles: what it lacks of them is unknown, not missing.
    cand_target.undetermined_subtitles = None;
    let mut cand = candidate.clone();
    cand.cutoff_not_met = false;
    // "Original" (a German DL release: German plus the original audio) is the item's original
    // language. Without one known it stays undetermined.
    if let Some(original) = subject.original {
        for t in cand.release_langs.iter_mut().filter(|t| t.lang.is_none() && t.raw.eq_ignore_ascii_case("original")) {
            t.lang = Some(original);
        }
    }
    // When the release names its languages, those stand in for its audio
    // tracks: a language it doesn't name is then known to be missing. With no
    // such label the audio stays unknown.
    let release_known = !cand.release_langs.is_empty() && cand.release_langs.iter().all(|t| t.lang.is_some());
    if release_known && cand.audio.is_none() {
        cand.audio = Some(cand.release_langs.clone());
    }
    let cand_finding = evaluate(&cand_target, subject.original, &cand);
    let cand_accept = cand_finding.trace.accept.unwrap_or(Tri::Unknown);
    let cand_preferred = cand_finding.trace.preferred.unwrap_or(cand_accept);
    let cand_kinds = cand_finding.kinds;

    let mut improves: Vec<&str> = vec![];
    let mut blocks: Vec<&str> = vec![];
    let mut unverified = false;
    // The current file has what the target wants and the download may or may not: no proof of a
    // loss, but nothing else it improves may outweigh that either.
    let mut at_risk = false;

    if let Some(p) = subject.profile
        && let Some((_, false)) = p.place(&cand.quality.name)
    {
        blocks.push("quality_not_allowed");
    }

    match current {
        None => {
            // Any alternative fills a missing file, preferred or not.
            if cand_accept == Tri::Fail || cand_kinds & kinds::QUALITY != 0 {
                blocks.push("known_violation");
            } else {
                improves.push("fills_missing");
            }
        }
        Some(cur) => {
            let cur_finding = evaluate(subject.target, subject.original, cur);
            match cur_finding.status {
                rules::Status::Ok => {
                    blocks.push("current_meets_target");
                    // The *arr ranks quality above its language scores, so it takes a higher
                    // quality in the fallback language over this file. Name the loss: it keeps
                    // the *arr's own upgrade rule from speaking for such a download.
                    let cur_accept = cur_finding.trace.accept.unwrap_or(Tri::Pass);
                    let cur_preferred = cur_finding.trace.preferred.unwrap_or(cur_accept);
                    if (cur_accept == Tri::Pass && cand_accept == Tri::Fail)
                        || (cur_preferred == Tri::Pass && cand_preferred == Tri::Fail)
                    {
                        blocks.push("loses_language");
                    }
                }
                rules::Status::Excluded => blocks.push("current_meets_target"),
                rules::Status::Unknown => blocks.push("current_unverified"),
                rules::Status::Missing => blocks.push("current_unverified"),
                rules::Status::Violation => {
                    let cur_accept = cur_finding.trace.accept.unwrap_or(Tri::Unknown);
                    match (cur_accept, cand_accept) {
                        (Tri::Fail, Tri::Pass) => {
                            let subs =
                                cur_finding.kinds & kinds::SUBTITLE != 0 && cur_finding.kinds & kinds::AUDIO == 0;
                            improves.push(if subs { "subtitles" } else { "audio_language" });
                        }
                        (Tri::Fail, Tri::Unknown) => unverified = true,
                        (Tri::Pass, Tri::Fail) | (Tri::Unknown, Tri::Fail) => blocks.push("loses_language"),
                        (Tri::Pass, Tri::Unknown) => at_risk = true,
                        // Both pass: only reaching or leaving the preferred
                        // alternatives (`upgrade_until`) changes anything.
                        (Tri::Pass, Tri::Pass) => {
                            match (cur_finding.trace.preferred.unwrap_or(Tri::Pass), cand_preferred) {
                                (Tri::Fail, Tri::Pass) => improves.push("preferred_alternative"),
                                (Tri::Fail, Tri::Unknown) => unverified = true,
                                (Tri::Pass, Tri::Fail) | (Tri::Unknown, Tri::Fail) => blocks.push("loses_language"),
                                (Tri::Pass, Tri::Unknown) => at_risk = true,
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                    let cmp = compare_quality(subject.profile, &cur.quality, &cand.quality);
                    // The file is in violation anyway, so a quality the *arr itself still wants
                    // counts too, even where the target leaves quality to the *arr.
                    let arr_wants = cur.cutoff_not_met && subject.profile.is_some_and(|p| p.upgrade_allowed);
                    if cur_finding.kinds & kinds::QUALITY != 0 {
                        match cmp {
                            Some(Ordering::Greater) => improves.push("quality"),
                            Some(Ordering::Less) => blocks.push("lower_quality"),
                            _ => {}
                        }
                    } else if cand_kinds & kinds::QUALITY != 0 {
                        blocks.push("lower_quality");
                    } else if arr_wants && cmp == Some(Ordering::Greater) {
                        improves.push("quality");
                    }
                    if cand.cf_score < cur.cf_score {
                        blocks.push("lower_custom_format_score");
                    }
                }
            }
        }
    }

    let decision = if !blocks.is_empty() {
        Decision::NotBetter
    } else if at_risk {
        // Unknown is neither a loss nor a gain (§4): an unlabelled release may lack the language
        // the current file has, so a better quality alone does not make it better.
        improves.clear();
        blocks.push("language_unverified");
        Decision::Unverifiable
    } else if !improves.is_empty() {
        Decision::Better
    } else if unverified {
        blocks.push("language_unverified");
        Decision::Unverifiable
    } else {
        blocks.push("no_improvement");
        Decision::NotBetter
    };
    // `current_unverified` is a lack of facts, not proof.
    let decision = if decision == Decision::NotBetter && blocks == ["current_unverified"] {
        Decision::Unverifiable
    } else {
        decision
    };
    let inferred = decision == Decision::Better
        && release_known
        && improves.iter().any(|i| matches!(*i, "audio_language" | "preferred_alternative"));
    // Losing a wanted language, or a quality the profile refuses, outweighs any score.
    let arr_upgrade = decision == Decision::NotBetter
        && cand_accept != Tri::Fail
        && !blocks.iter().any(|b| matches!(*b, "loses_language" | "quality_not_allowed"))
        && current.is_some_and(|cur| arr_upgrade(subject.profile, cur, candidate));
    Verdict {
        decision,
        improves: improves.into_iter().map(str::to_owned).collect(),
        blocks: blocks.into_iter().map(str::to_owned).collect(),
        inferred,
        arr_upgrade,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Track, parse_track_list};

    fn target() -> TargetDef {
        serde_json::from_value(serde_json::json!({
            "name": "German",
            "accept": [{ "audio": { "any_of": ["deu"] } }],
            "quality": { "use_arr_cutoff": true, "min_resolution": 720 }
        }))
        .unwrap()
    }

    fn profile() -> QualityProfile {
        serde_json::from_value(serde_json::json!({
            "id": 1, "name": "HD", "upgradeAllowed": true, "cutoff": 3,
            "items": [
                {"quality": {"id": 1, "name": "SDTV", "resolution": 480}, "items": [], "allowed": false},
                {"quality": {"id": 4, "name": "HDTV-720p", "resolution": 720}, "items": [], "allowed": true},
                {"quality": {"id": 9, "name": "HDTV-1080p", "resolution": 1080}, "items": [], "allowed": true},
                {"quality": {"id": 3, "name": "WEBDL-1080p", "resolution": 1080}, "items": [], "allowed": true},
                {"quality": {"id": 7, "name": "Bluray-1080p", "resolution": 1080}, "items": [], "allowed": true}
            ]
        }))
        .unwrap()
    }

    fn q(name: &str, resolution: u32) -> QualityInfo {
        QualityInfo { name: name.into(), resolution, source: String::new() }
    }

    /// A library file with mediaInfo.
    fn current(audio: &str, quality: QualityInfo, cutoff_not_met: bool) -> FileEvidence {
        FileEvidence {
            file_id: 1,
            audio: Some(parse_track_list(audio)),
            embedded_subs: Some(vec![]),
            external_subs: Some(vec![]),
            quality,
            cutoff_not_met,
            ..FileEvidence::default()
        }
    }

    /// A download: release languages only.
    fn download(langs: &[&str], quality: QualityInfo) -> FileEvidence {
        FileEvidence {
            release_langs: langs
                .iter()
                .map(|l| Track { raw: (*l).into(), lang: Lang::parse(l), declared: false })
                .collect(),
            quality,
            ..FileEvidence::default()
        }
    }

    fn run(cur: Option<&FileEvidence>, cand: &FileEvidence, profile: Option<&QualityProfile>) -> Verdict {
        let t = target();
        verify(&Subject { target: &t, original: Lang::parse("eng"), profile }, cur, cand)
    }

    #[test]
    fn a_wrong_language_file_is_replaced_by_the_right_one() {
        let cur = current("eng", q("WEBDL-1080p", 1080), false);
        let cand = download(&["German"], q("WEBDL-1080p", 1080));
        let v = run(Some(&cur), &cand, Some(&profile()));
        assert_eq!(v.decision, Decision::Better, "{v:?}");
        assert_eq!(v.improves, ["audio_language"]);
        assert!(v.inferred, "the language came from the release name");
    }

    #[test]
    fn an_unlabelled_download_proves_nothing() {
        let cur = current("eng", q("WEBDL-1080p", 1080), false);
        let cand = download(&[], q("Bluray-1080p", 1080));
        let v = run(Some(&cur), &cand, Some(&profile()));
        assert_eq!(v.decision, Decision::Unverifiable, "{v:?}");
        assert_eq!(v.blocks, ["language_unverified"]);

        // "Assume original" must not turn silence into a pass.
        let mut t = target();
        t.undetermined_audio = UndeterminedAudio::AssumeOriginal;
        t.accept = serde_json::from_value(serde_json::json!([{ "audio": { "any_of": ["eng"] } }])).unwrap();
        let cur = current("fra", q("WEBDL-1080p", 1080), false);
        let v = verify(&Subject { target: &t, original: Lang::parse("eng"), profile: None }, Some(&cur), &cand);
        assert_ne!(v.decision, Decision::Better, "{v:?}");
    }

    #[test]
    fn a_release_naming_another_language_is_no_fix_even_when_subtitles_could_save_it() {
        // Accepts German audio, or the original language with German subtitles.
        let t: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "household",
            "accept": [
                { "audio": { "any_of": ["deu"] } },
                { "audio": { "any_of": ["$original"] }, "subtitles": { "any_of": ["deu"] } }
            ]
        }))
        .unwrap();
        let subject = Subject { target: &t, original: Lang::parse("eng"), profile: None };
        let cur = current("fra", q("WEBDL-1080p", 1080), false);
        // Spanish audio can't become either alternative.
        let v = verify(&subject, Some(&cur), &download(&["Spanish"], q("WEBDL-1080p", 1080)));
        assert_eq!((v.decision, v.blocks.as_slice()), (Decision::NotBetter, &["no_improvement".to_owned()][..]));
        // English audio might carry German subtitles: unknown, not worse.
        let v = verify(&subject, Some(&cur), &download(&["English"], q("WEBDL-1080p", 1080)));
        assert_eq!(v.decision, Decision::Unverifiable, "{v:?}");
        let v = verify(&subject, Some(&cur), &download(&["German"], q("WEBDL-1080p", 1080)));
        assert_eq!(v.decision, Decision::Better, "{v:?}");
    }

    #[test]
    fn a_file_that_already_meets_the_target_is_left_alone() {
        let cur = current("deu", q("WEBDL-1080p", 1080), false);
        let cand = download(&["German"], q("Bluray-1080p", 1080));
        let v = run(Some(&cur), &cand, Some(&profile()));
        assert_eq!(v.decision, Decision::NotBetter);
        assert_eq!(v.blocks, ["current_meets_target"]);
    }

    #[test]
    fn current_without_mediainfo_is_unverifiable_not_worse() {
        let mut cur = current("", q("WEBDL-1080p", 1080), false);
        cur.audio = None;
        let cand = download(&["German"], q("WEBDL-1080p", 1080));
        let v = run(Some(&cur), &cand, Some(&profile()));
        assert_eq!(v.decision, Decision::Unverifiable, "{v:?}");
    }

    #[test]
    fn fixing_the_language_at_a_lower_but_acceptable_quality_is_better() {
        let cur = current("eng", q("Bluray-1080p", 1080), false);
        let cand = download(&["German"], q("HDTV-720p", 720));
        let v = run(Some(&cur), &cand, Some(&profile()));
        assert_eq!(v.decision, Decision::Better, "{v:?}");
    }

    #[test]
    fn dropping_below_the_minimum_resolution_is_not_better() {
        let cur = current("eng", q("Bluray-1080p", 1080), false);
        let cand = download(&["German"], q("SDTV", 480));
        let v = run(Some(&cur), &cand, None);
        assert_eq!(v.decision, Decision::NotBetter, "{v:?}");
        assert_eq!(v.blocks, ["lower_quality"]);
    }

    #[test]
    fn a_quality_the_profile_forbids_is_refused() {
        let cur = current("eng", q("WEBDL-1080p", 1080), false);
        let cand = download(&["German"], q("SDTV", 480));
        let v = run(Some(&cur), &cand, Some(&profile()));
        assert_eq!(v.decision, Decision::NotBetter);
        assert!(v.blocks.contains(&"quality_not_allowed".to_owned()), "{v:?}");
    }

    #[test]
    fn losing_the_language_for_quality_is_not_better() {
        // Language is right, quality falls short of the cutoff.
        let cur = current("deu", q("HDTV-720p", 720), true);
        let better_quality = download(&["English"], q("Bluray-1080p", 1080));
        let v = run(Some(&cur), &better_quality, Some(&profile()));
        assert_eq!(v.decision, Decision::NotBetter, "{v:?}");
        assert_eq!(v.blocks, ["loses_language"]);

        let both = download(&["German"], q("Bluray-1080p", 1080));
        let v = run(Some(&cur), &both, Some(&profile()));
        assert_eq!(v.decision, Decision::Better, "{v:?}");
        assert_eq!(v.improves, ["quality"]);
    }

    /// The *arr ranks the members of a quality group equal, so inside one group only the score
    /// decides: a lower score is no upgrade, whatever the order of the members.
    #[test]
    fn a_lower_score_in_the_same_quality_group_is_no_arr_upgrade() {
        let p: QualityProfile = serde_json::from_value(serde_json::json!({
            "id": 1, "name": "HD", "upgradeAllowed": true, "cutoff": 1000,
            "items": [
                {"id": 1000, "name": "WEB 1080p", "allowed": true, "items": [
                    {"quality": {"id": 15, "name": "WEBRip-1080p", "resolution": 1080}, "items": [], "allowed": true},
                    {"quality": {"id": 3, "name": "WEBDL-1080p", "resolution": 1080}, "items": [], "allowed": true}
                ]}
            ]
        }))
        .unwrap();
        let mut cur = current("jpn", q("WEBRip-1080p", 1080), true);
        cur.cf_score = 10;
        let mut cand = download(&["Japanese"], q("WEBDL-1080p", 1080));
        cand.cf_score = 9;
        assert!(!arr_upgrade(Some(&p), &cur, &cand));
        cand.cf_score = 10 + p.min_upgrade_format_score.max(1);
        assert!(arr_upgrade(Some(&p), &cur, &cand));
    }

    #[test]
    fn a_lower_custom_format_score_blocks() {
        let mut cur = current("eng", q("WEBDL-1080p", 1080), false);
        cur.cf_score = 50;
        let mut cand = download(&["German"], q("WEBDL-1080p", 1080));
        cand.cf_score = 10;
        let v = run(Some(&cur), &cand, None);
        assert_eq!(v.decision, Decision::NotBetter);
        assert_eq!(v.blocks, ["lower_custom_format_score"]);
        cand.cf_score = 50;
        assert_eq!(run(Some(&cur), &cand, None).decision, Decision::Better);
    }

    #[test]
    fn a_quality_upgrade_counts_only_where_the_cutoff_is_unmet() {
        let cand = download(&["German"], q("Bluray-1080p", 1080));
        let unmet = current("deu", q("HDTV-720p", 720), true);
        assert_eq!(run(Some(&unmet), &cand, Some(&profile())).decision, Decision::Better);
        let met = current("deu", q("HDTV-720p", 720), false);
        let v = run(Some(&met), &cand, Some(&profile()));
        assert_eq!((v.decision, v.blocks.as_slice()), (Decision::NotBetter, &["current_meets_target".to_owned()][..]));
        // Same quality again is no upgrade.
        let same = current("deu", q("Bluray-1080p", 1080), true);
        let v = run(Some(&same), &cand, Some(&profile()));
        assert_eq!(v.blocks, ["no_improvement"]);
    }

    #[test]
    fn a_missing_item_takes_any_download_without_a_known_violation() {
        let ok = download(&["German"], q("WEBDL-1080p", 1080));
        let v = run(None, &ok, Some(&profile()));
        assert_eq!((v.decision, v.improves.as_slice()), (Decision::Better, &["fills_missing".to_owned()][..]));
        let unlabelled = download(&[], q("WEBDL-1080p", 1080));
        assert_eq!(run(None, &unlabelled, Some(&profile())).decision, Decision::Better);
        let too_small = download(&["German"], q("SDTV", 480));
        assert_eq!(run(None, &too_small, None).blocks, ["known_violation"]);
        let wrong = download(&["French"], q("WEBDL-1080p", 1080));
        assert_eq!(run(None, &wrong, None).blocks, ["known_violation"]);
    }

    #[test]
    fn upgrade_until_counts_reaching_a_preferred_alternative() {
        // German audio is preferred; original audio with German subtitles is kept meanwhile.
        let t: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "household",
            "accept": [
                { "audio": { "any_of": ["deu"] } },
                { "audio": { "any_of": ["$original"] }, "subtitles": { "any_of": ["deu"] } }
            ],
            "upgrade_until": 1
        }))
        .unwrap();
        let subject = Subject { target: &t, original: Lang::parse("eng"), profile: None };
        let mut fallback = current("eng", q("WEBDL-1080p", 1080), false);
        fallback.embedded_subs = Some(parse_track_list("ger"));

        let v = verify(&subject, Some(&fallback), &download(&["German"], q("WEBDL-1080p", 1080)));
        assert_eq!((v.decision, v.improves.as_slice()), (Decision::Better, &["preferred_alternative".to_owned()][..]));
        assert!(v.inferred);
        // Another fallback-only release improves nothing.
        let v = verify(&subject, Some(&fallback), &download(&["English"], q("WEBDL-1080p", 1080)));
        assert_ne!(v.decision, Decision::Better, "{v:?}");

        // A file on the preferred alternative must not drop to the fallback for quality.
        let preferred = current("ger", q("HDTV-720p", 720), true);
        let mut cand = download(&["English"], q("WEBDL-1080p", 1080));
        cand.embedded_subs = Some(parse_track_list("ger"));
        cand.audio = Some(parse_track_list("eng"));
        let v = verify(&subject, Some(&preferred), &cand);
        assert!(v.blocks.contains(&"loses_language".to_owned()), "{v:?}");

        // A fallback still fills a missing file.
        let v = verify(&subject, None, &cand);
        assert_eq!(v.decision, Decision::Better, "{v:?}");
    }
    #[test]
    fn a_better_quality_counts_on_a_fallback_file_while_the_arr_cutoff_is_unmet() {
        // A "German household" target leaves quality to the *arr; an English+Japanese HDTV
        // episode passes only a fallback alternative, and a Dual Audio Bluray of it waited as
        // "no improvement" although the *arr asked for it.
        let t: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "German household",
            "accept": [
                { "audio": { "all_of": ["deu", "eng"] } },
                { "audio": { "any_of": ["deu"] } },
                { "audio": { "any_of": ["eng"] } }
            ],
            "quality": { "use_arr_cutoff": false },
            "undetermined_audio": "fail",
            "upgrade_until": 2
        }))
        .unwrap();
        let p = profile();
        let subject = Subject { target: &t, original: Lang::parse("jpn"), profile: Some(&p) };
        let bluray = download(&["English", "Japanese"], q("Bluray-1080p", 1080));

        let hdtv = current("eng/jpn", q("HDTV-1080p", 1080), true);
        let v = verify(&subject, Some(&hdtv), &bluray);
        assert_eq!((v.decision, v.improves.as_slice()), (Decision::Better, &["quality".to_owned()][..]), "{v:?}");

        // The *arr's cutoff is met: nothing to gain.
        let met = current("eng/jpn", q("HDTV-1080p", 1080), false);
        assert_eq!(verify(&subject, Some(&met), &bluray).blocks, ["no_improvement"]);
        // A profile that allows no upgrades.
        let mut frozen = profile();
        frozen.upgrade_allowed = false;
        let s = Subject { profile: Some(&frozen), ..subject };
        assert_eq!(verify(&s, Some(&hdtv), &bluray).blocks, ["no_improvement"]);
        // Equal quality is no upgrade, and the language must not get worse on the way.
        let same = current("eng/jpn", q("Bluray-1080p", 1080), true);
        assert_eq!(verify(&subject, Some(&same), &bluray).blocks, ["no_improvement"]);
        let japanese = download(&["Japanese"], q("Bluray-1080p", 1080));
        assert_eq!(verify(&subject, Some(&hdtv), &japanese).blocks, ["loses_language"]);
        // A file on the preferred alternative meets the target and stays: the Bluray would
        // cost it its German.
        let german = current("ger", q("HDTV-1080p", 1080), true);
        assert_eq!(verify(&subject, Some(&german), &bluray).blocks, ["current_meets_target", "loses_language"]);
    }

    /// `profile()` with the score rules of a real *arr profile.
    fn scored(allowed: bool) -> QualityProfile {
        let mut p = profile();
        p.upgrade_allowed = allowed;
        p.cutoff_format_score = 500;
        p.min_upgrade_format_score = 50;
        p
    }

    fn with_score(mut f: FileEvidence, score: i64) -> FileEvidence {
        f.cf_score = score;
        f
    }

    #[test]
    fn the_arr_rules_decide_whether_a_better_release_is_an_upgrade() {
        let p = scored(true);
        let cur = |score| with_score(current("ger", q("HDTV-720p", 720), false), score);
        let better = |score| with_score(download(&["German"], q("WEBDL-1080p", 1080)), score);

        // The file's score reached the cutoff: the *arr stops upgrading, so it is no upgrade.
        let v = run(Some(&cur(600)), &better(900), Some(&p));
        assert_eq!((v.decision, v.arr_upgrade), (Decision::NotBetter, false), "{v:?}");
        // Below the cutoff score, a better quality is an upgrade the download must keep.
        let v = run(Some(&cur(0)), &better(0), Some(&p));
        assert_eq!((v.decision, v.arr_upgrade), (Decision::NotBetter, true), "{v:?}");
        // The profile forbids upgrades.
        assert!(!run(Some(&cur(0)), &better(0), Some(&scored(false))).arr_upgrade);
        // No profile, no opinion.
        assert!(!run(Some(&cur(0)), &better(0), None).arr_upgrade);
    }

    #[test]
    fn at_equal_quality_the_score_must_rise_by_the_minimum() {
        let p = scored(true);
        let cur = with_score(current("ger", q("WEBDL-1080p", 1080), false), 100);
        let cand = |score| with_score(download(&["German"], q("WEBDL-1080p", 1080)), score);
        assert!(!run(Some(&cur), &cand(100), Some(&p)).arr_upgrade, "same score");
        assert!(!run(Some(&cur), &cand(120), Some(&p)).arr_upgrade, "+20 is below minUpgradeFormatScore 50");
        assert!(run(Some(&cur), &cand(150), Some(&p)).arr_upgrade);
        assert!(!run(Some(&cur), &cand(50), Some(&p)).arr_upgrade, "a lower score is never an upgrade");
        // A worse quality is not rescued by its score.
        let worse = with_score(download(&["German"], q("HDTV-720p", 720)), 900);
        assert!(!run(Some(&cur), &worse, Some(&p)).arr_upgrade);
    }

    #[test]
    fn a_score_never_outweighs_a_lost_language() {
        let p = scored(true);
        let cur = with_score(current("ger", q("HDTV-720p", 720), false), 0);
        let english = with_score(download(&["English"], q("WEBDL-1080p", 1080)), 900);
        let v = run(Some(&cur), &english, Some(&p));
        assert_eq!((v.decision, v.arr_upgrade), (Decision::NotBetter, false), "{v:?}");
    }

    #[test]
    fn a_better_quality_never_speaks_for_losing_the_language_of_a_file_that_meets_its_target() {
        // A German film below the profile's cutoff quality could be replaced by an English Remux,
        // because the *arr ranks quality above its language scores. The file met its target, so
        // the loss was never named and the *arr's rule spoke for the download.
        let t = household();
        let p = scored(true);
        let subject = Subject { target: &t, original: Lang::parse("eng"), profile: Some(&p) };
        let german = with_score(current("ger/eng", q("WEBDL-1080p", 1080), true), 600);
        let bluray = |langs: &[&str], score| with_score(download(langs, q("Bluray-1080p", 1080)), score);

        let v = verify(&subject, Some(&german), &bluray(&["English"], 100));
        assert_eq!(v.blocks, ["current_meets_target", "loses_language"], "{v:?}");
        assert_eq!((v.decision, v.arr_upgrade), (Decision::NotBetter, false), "{v:?}");
        // A language no alternative takes is a loss as well.
        let v = verify(&subject, Some(&german), &bluray(&["French"], 100));
        assert_eq!(v.blocks, ["current_meets_target", "loses_language"], "{v:?}");
        assert!(!v.arr_upgrade, "{v:?}");

        // The same languages in a better quality stay the *arr's upgrade.
        let v = verify(&subject, Some(&german), &bluray(&["German", "English"], 600));
        assert_eq!(v.blocks, ["current_meets_target"], "{v:?}");
        assert!(v.arr_upgrade, "{v:?}");
        // So does a release that names no language: unknown is no proof of a loss.
        let v = verify(&subject, Some(&german), &bluray(&[], 100));
        assert_eq!(v.blocks, ["current_meets_target"], "{v:?}");
        assert!(v.arr_upgrade, "{v:?}");
    }

    /// The "German household" example target (SPEC §4.2), quality left to the *arr.
    fn household() -> TargetDef {
        serde_json::from_value(serde_json::json!({
            "name": "German household",
            "accept": [
                { "audio": { "all_of": ["deu", "eng"] } },
                { "audio": { "any_of": ["deu"] } },
                { "audio": { "any_of": ["eng"] } },
                { "audio": { "any_of": ["$original"] }, "subtitles": { "any_of": ["eng", "deu"] } }
            ],
            "quality": { "use_arr_cutoff": false },
            "undetermined_audio": "fail",
            "upgrade_until": 2
        }))
        .unwrap()
    }

    #[test]
    fn unknown_languages_are_no_loss_and_no_gain() {
        // Sonarr lists "DUAL"/"Tri Audio" anime releases with no language word as the
        // series' original language; once that guess is dropped the download's audio is unknown.
        // Such downloads were removed as `loses_language` on that guess.
        let t = household();
        let p = profile();
        let subject = Subject { target: &t, original: Lang::parse("jpn"), profile: Some(&p) };
        // An English file reaches only a fallback alternative, so the *arr cutoff still counts.
        let english = current("eng/jpn", q("HDTV-1080p", 1080), true);
        let unlabelled = download(&[], q("Bluray-1080p", 1080));
        let v = verify(&subject, Some(&english), &unlabelled);
        assert_eq!(
            (v.decision, v.blocks.as_slice()),
            (Decision::Unverifiable, &["language_unverified".to_owned()][..])
        );
        // Better quality never outweighs a language it might lose.
        assert!(v.improves.is_empty(), "{v:?}");

        // A release that names a language the target does not take still loses it.
        let v = verify(&subject, Some(&english), &download(&["French"], q("Bluray-1080p", 1080)));
        assert_eq!(v.blocks, ["loses_language"], "{v:?}");
    }

    #[test]
    fn original_in_the_release_languages_is_the_items_original() {
        // Radarr lists a German DL release as German + Original. A target that wants both German
        // and English audio is met by it only through "Original".
        let t: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "both", "accept": [{ "audio": { "all_of": ["deu", "eng"] } }]
        }))
        .unwrap();
        let subject = Subject { target: &t, original: Lang::parse("eng"), profile: None };
        let german = current("ger", q("WEBDL-1080p", 1080), false);
        let dl = FileEvidence {
            release_langs: vec![
                Track { raw: "German".into(), lang: Lang::parse("German"), declared: false },
                Track { raw: "Original".into(), lang: None, declared: false },
            ],
            quality: q("Bluray-1080p", 1080),
            ..FileEvidence::default()
        };
        let v = verify(&subject, Some(&german), &dl);
        assert_eq!(
            (v.decision, v.improves.as_slice()),
            (Decision::Better, &["audio_language".to_owned()][..]),
            "{v:?}"
        );

        // Without a known original language "Original" stays undetermined.
        let unknown = Subject { original: None, ..subject };
        assert_eq!(verify(&unknown, Some(&german), &dl).decision, Decision::Unverifiable);
    }
}
