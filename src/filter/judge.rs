//! The rules of docs/specs/release-filter.md §4: is predatarr sure the instance would reject this
//! release? Pure: everything it needs is passed in.

use serde::Serialize;
use utoipa::ToSchema;

use crate::arr::MainKind;
use crate::arr::models::{ProfileItem, QualityProfile};
use crate::rules::{FileEvidence, Tri};

use super::formats::{self, Formats, Release};
use super::limits::{Bounds, SizeDoubt, WordsDoubt};
use super::quality::Parsed;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    /// R1: the profile does not allow the release's quality.
    QualityNotAllowed,
    /// R2: the custom-format score cannot reach `minFormatScore`.
    BelowMinFormatScore,
    /// R3: the item's file is as good or better.
    NotAnUpgrade,
    /// R4: the release is smaller or larger than the *arr takes.
    SizeLimit,
    /// R5: a release profile wants a word it lacks, or refuses one it has.
    ReleaseProfile,
}

impl Rule {
    /// In the order of the counters ([`super::service::Counts::by_rule`]).
    pub const ALL: [Rule; 5] =
        [Rule::QualityNotAllowed, Rule::BelowMinFormatScore, Rule::NotAnUpgrade, Rule::SizeLimit, Rule::ReleaseProfile];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::QualityNotAllowed => "quality_not_allowed",
            Self::BelowMinFormatScore => "below_min_format_score",
            Self::NotAnUpgrade => "not_an_upgrade",
            Self::SizeLimit => "size_limit",
            Self::ReleaseProfile => "release_profile",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Removed: every judging profile rejects it; `rule` and `profile` name the first one's reason.
    Remove { rule: Rule, profile: i64 },
    /// Kept. `unsure`: no profile wants it for sure, and some profile could not decide a rule.
    Keep { unsure: bool },
}

/// What the upgrade rule needs of an item's file. Only made when the *arr reported its score and
/// cutoff state, so a missing value never reads as "cutoff met".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct FileFacts {
    pub quality: String,
    pub cf_score: i64,
    pub cutoff_not_met: bool,
    pub revision: FileRevision,
    /// `MediaManagement::prefers_revisions` of the file's *arr; `None`: not known.
    #[serde(skip)]
    pub prefers_revisions: Option<bool>,
}

/// Where an item's file stands against a first release of its own quality, as the *arr's upgrade
/// rules see it (spec §4.3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileRevision {
    /// A first release, or the *arr does not prefer revisions ("Propers and Repacks: Do not
    /// Prefer"): the score decides.
    #[default]
    First,
    /// A PROPER, REPACK or v2 the *arr prefers: it refuses every first release of the same
    /// quality, whatever its score ("Existing file on disk is of equal or higher revision").
    Held,
    /// A revision, and whether the *arr prefers them is not known.
    Unknown,
}

impl FileFacts {
    /// `prefers_revisions`: `MediaManagement::prefers_revisions` of the file's *arr.
    pub fn of(e: &FileEvidence, prefers_revisions: Option<bool>) -> Option<Self> {
        let revision = match (e.revised, prefers_revisions) {
            (false, _) | (true, Some(false)) => FileRevision::First,
            (true, Some(true)) => FileRevision::Held,
            (true, None) => FileRevision::Unknown,
        };
        e.scored.then(|| Self {
            quality: e.quality.name.clone(),
            cf_score: e.cf_score,
            cutoff_not_met: e.cutoff_not_met,
            revision,
            prefers_revisions,
        })
    }
}

/// Whom a release is judged for (spec §3.1).
pub struct Subject<'a> {
    pub kind: MainKind,
    /// The profiles that judge; with several, all of them must reject.
    pub profiles: Vec<&'a QualityProfile>,
    /// The item's file, when the upgrade rule applies to this request.
    pub file: Option<&'a FileFacts>,
}

/// Rank of a quality in a profile, 0 = lowest; qualities of one group share a rank, as in the
/// *arr. With whether the profile allows it for sure: the top-level item (the group) and the
/// quality's own entry both say no.
fn rank(profile: &QualityProfile, name: &str) -> Option<(usize, bool)> {
    let named = |i: &ProfileItem| i.quality.as_ref().is_some_and(|q| q.name.eq_ignore_ascii_case(name));
    profile.items.iter().enumerate().find_map(|(pos, item)| {
        if named(item) {
            return Some((pos, !item.allowed));
        }
        let member = item.items.iter().find(|m| named(m))?;
        Some((pos, !item.allowed && !member.allowed))
    })
}

/// Why one rule could not decide for one profile (spec §7, the diagnostics).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QualityDoubt {
    /// predatarr could not parse the quality for sure (`Parsed::unparsed` says why).
    Unparsed,
    /// The parsed quality is not in the profile's list.
    NotListed,
}

/// Why the upgrade rule (R3) could not decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpgradeDoubt {
    /// The release's quality is unknown or not in the profile.
    ReleaseQuality,
    /// The file's quality is not in the profile.
    FileQuality,
    /// Equal quality and a PROPER/REPACK/v2: maybe the *arr's revision upgrade, which it takes even
    /// at the cutoff. Or the file is one, and whether the *arr prefers revisions is not known.
    Revision,
    /// Equal quality, and the score interval straddles the file's score + the minimum step.
    Score,
}

/// What a profile that kept a release could not decide. All `None`/`false`: kept for sure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Doubt {
    pub quality: Option<QualityDoubt>,
    /// The score interval straddles `minFormatScore`: some custom format is unknown.
    pub score: bool,
    pub size: Option<SizeDoubt>,
    pub words: Option<WordsDoubt>,
    pub upgrade: Option<UpgradeDoubt>,
}

impl Doubt {
    pub fn unsure(&self) -> bool {
        self.quality.is_some() || self.score || self.size.is_some() || self.words.is_some() || self.upgrade.is_some()
    }
}

/// One profile's verdict: the rule that rejects for sure, or what stayed undecided. `bounds` is the same
/// for every profile.
fn one(
    subject: &Subject<'_>,
    p: &QualityProfile,
    parsed: &Parsed,
    score: (i64, i64),
    bounds: Bounds,
) -> Result<Rule, Doubt> {
    let mut doubt = Doubt::default();
    let quality = parsed.quality.map(|q| q.name(subject.kind));
    let placed = quality.and_then(|n| rank(p, n));
    match placed {
        Some((_, true)) => return Ok(Rule::QualityNotAllowed),
        Some(_) => {}
        None if quality.is_some() => doubt.quality = Some(QualityDoubt::NotListed),
        None => doubt.quality = Some(QualityDoubt::Unparsed),
    }
    let (low, high) = score;
    if high < p.min_format_score {
        return Ok(Rule::BelowMinFormatScore);
    }
    doubt.score = low < p.min_format_score;
    match bounds.size {
        Ok(true) => return Ok(Rule::SizeLimit),
        Ok(false) => {}
        Err(why) => doubt.size = Some(why),
    }
    match bounds.words {
        Ok(true) => return Ok(Rule::ReleaseProfile),
        Ok(false) => {}
        Err(why) => doubt.words = Some(why),
    }
    if let Some(file) = subject.file {
        match not_an_upgrade(p, file, placed.map(|(r, _)| r), parsed.revised, score) {
            Ok(true) => return Ok(Rule::NotAnUpgrade),
            Ok(false) => {}
            Err(why) => doubt.upgrade = Some(why),
        }
    }
    Err(doubt)
}

/// R3 (spec §4.3): `Ok(true)` only when the *arr's own upgrade rules surely refuse, `Ok(false)`
/// when they surely do not (a better quality, or a sure score rise), else why predatarr cannot
/// tell.
fn not_an_upgrade(
    p: &QualityProfile,
    file: &FileFacts,
    release_rank: Option<usize>,
    revised: bool,
    (low, high): (i64, i64),
) -> Result<bool, UpgradeDoubt> {
    if !p.upgrade_allowed {
        return Ok(true);
    }
    // At the cutoff only a higher revision of the file's own quality is still taken, and only by an
    // *arr that prefers revisions (spec §13 P17).
    let cutoff_met = !file.cutoff_not_met && file.cf_score >= p.cutoff_format_score;
    if cutoff_met && (!revised || file.prefers_revisions == Some(false)) {
        return Ok(true);
    }
    let release = release_rank.ok_or(UpgradeDoubt::ReleaseQuality)?;
    let (current, _) = rank(p, &file.quality).ok_or(UpgradeDoubt::FileQuality)?;
    if release != current {
        return Ok(cutoff_met || release < current);
    }
    if revised {
        return Err(UpgradeDoubt::Revision);
    }
    // A first release against a file the *arr holds above it: refused before any score is read.
    match file.revision {
        FileRevision::Held => return Ok(true),
        FileRevision::Unknown => return Err(UpgradeDoubt::Revision),
        FileRevision::First => {}
    }
    let needed = file.cf_score.saturating_add(p.min_upgrade_format_score.max(1));
    if high < needed {
        Ok(true)
    } else if low >= needed {
        Ok(false)
    } else {
        Err(UpgradeDoubt::Score)
    }
}

/// Where a release's quality stands in a profile, for the explain view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    Allowed,
    NotAllowed,
    /// The profile does not list the parsed quality (judged unknown).
    NotListed,
    /// predatarr could not parse the quality for sure.
    Unknown,
}

/// How a profile treats `parsed`'s quality.
pub fn placement(kind: MainKind, profile: &QualityProfile, parsed: &Parsed) -> Placement {
    match parsed.quality.map(|q| rank(profile, q.name(kind))) {
        None => Placement::Unknown,
        Some(None) => Placement::NotListed,
        Some(Some((_, true))) => Placement::NotAllowed,
        Some(Some((_, false))) => Placement::Allowed,
    }
}

/// A profile with its score interval for a release and its answer: `Ok` the rule that rejects
/// for sure, `Err(doubt)` kept, with what it could not decide.
pub type Answer<'p> = (&'p QualityProfile, (i64, i64), Result<Rule, Doubt>);

/// Every judging profile's answer, in `subject` order. `judge` stops at the first sure keep; this
/// asks them all.
pub fn each<'p>(subject: &Subject<'p>, matches: &[(i64, Tri)], parsed: &Parsed, bounds: Bounds) -> Vec<Answer<'p>> {
    subject
        .profiles
        .iter()
        .map(|p| {
            let score = formats::score(p, matches);
            (*p, score, one(subject, p, parsed, score, bounds))
        })
        .collect()
}

/// Judge one release for `subject`.
pub fn judge(subject: &Subject<'_>, formats: &Formats, release: &Release<'_>, bounds: Bounds) -> Verdict {
    if subject.profiles.is_empty() {
        return Verdict::Keep { unsure: true };
    }
    let matches = formats.evaluate(release);
    let mut first: Option<(Rule, i64)> = None;
    let mut unsure = false;
    for p in &subject.profiles {
        match one(subject, p, release.parsed, formats::score(p, &matches), bounds) {
            Ok(rule) => {
                first.get_or_insert((rule, p.id));
            }
            // One profile that surely wants it keeps it for sure, whatever the others could not
            // decide: knowing more would not remove it.
            Err(d) if !d.unsure() => return Verdict::Keep { unsure: false },
            Err(_) => unsure = true,
        }
    }
    match first {
        Some((rule, profile)) if !unsure => Verdict::Remove { rule, profile },
        _ => Verdict::Keep { unsure: true },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::facts::Facts;
    use crate::filter::quality;
    use crate::rules::QualityInfo;
    use serde_json::json;

    fn q(id: i64, name: &str, res: i64, allowed: bool) -> serde_json::Value {
        json!({ "quality": { "id": id, "name": name, "resolution": res }, "allowed": allowed, "items": [] })
    }

    /// Profile: SDTV, WEB 720p group (WEBDL/WEBRip), Bluray-720p, WEBDL-1080p, Bluray-1080p,
    /// Remux-1080p; 1080p and up allowed, cutoff Bluray-1080p.
    fn profile(id: i64) -> QualityProfile {
        serde_json::from_value(json!({
            "id": id, "name": "HD", "upgradeAllowed": true, "cutoff": 7,
            "minFormatScore": 0, "cutoffFormatScore": 100, "minUpgradeFormatScore": 10,
            "items": [
                q(1, "SDTV", 480, false),
                { "id": 1000, "name": "WEB 720p", "allowed": false, "items": [
                    q(5, "WEBDL-720p", 720, false), q(14, "WEBRip-720p", 720, false) ] },
                q(6, "Bluray-720p", 720, false),
                q(3, "WEBDL-1080p", 1080, true),
                q(7, "Bluray-1080p", 1080, true),
                q(30, "Remux-1080p", 1080, true),
            ],
            "formatItems": [ { "format": 1, "score": 50 }, { "format": 2, "score": -100 } ]
        }))
        .unwrap()
    }

    fn formats() -> Formats {
        let cfs: Vec<crate::arr::models::CustomFormat> = serde_json::from_value(json!([
            { "id": 1, "name": "x265", "specifications": [ { "implementation": "ReleaseTitleSpecification",
              "fields": [ { "name": "value", "value": "\\bx265\\b" } ] } ] },
            { "id": 2, "name": "LQ", "specifications": [ { "implementation": "ReleaseGroupSpecification",
              "fields": [ { "name": "value", "value": "^LQ$" } ] } ] },
        ]))
        .unwrap();
        Formats::build(MainKind::Radarr, &cfs)
    }

    fn evidence(quality: &str, score: i64, cutoff_not_met: bool) -> FileEvidence {
        FileEvidence {
            quality: QualityInfo { name: quality.into(), ..Default::default() },
            cf_score: score,
            cutoff_not_met,
            scored: true,
            ..Default::default()
        }
    }

    fn file(quality: &str, score: i64, cutoff_not_met: bool) -> FileFacts {
        FileFacts::of(&evidence(quality, score, cutoff_not_met), None).unwrap()
    }

    fn verdict(profiles: &[&QualityProfile], file: Option<&FileFacts>, title: &str) -> Verdict {
        let subject = Subject { kind: MainKind::Radarr, profiles: profiles.to_vec(), file };
        let parsed = quality::parse(title, MainKind::Radarr);
        judge(
            &subject,
            &formats(),
            &Release { title, size: 0, parsed: &parsed, facts: &Facts::default() },
            Bounds::default(),
        )
    }

    fn removed(v: Verdict) -> Option<Rule> {
        match v {
            Verdict::Remove { rule, .. } => Some(rule),
            Verdict::Keep { .. } => None,
        }
    }

    #[test]
    fn quality_and_score_rules() {
        let p = profile(1);
        let ps = [&p];
        assert_eq!(removed(verdict(&ps, None, "Movie.2020.720p.BluRay.x264-GRP")), Some(Rule::QualityNotAllowed));
        // a group member is refused only when the group and the member both say no
        assert_eq!(removed(verdict(&ps, None, "Movie.2020.720p.WEBRip.x264-GRP")), Some(Rule::QualityNotAllowed));
        assert_eq!(removed(verdict(&ps, None, "Movie.2020.1080p.BluRay.x264-GRP")), None);
        assert_eq!(removed(verdict(&ps, None, "Movie.2020.1080p.BluRay.x264-LQ")), Some(Rule::BelowMinFormatScore));
        // unknown quality: kept, and marked unsure
        assert_eq!(verdict(&ps, None, "Movie.2020.1080p.x264-GRP"), Verdict::Keep { unsure: true });
        // a quality the profile does not list: kept
        assert_eq!(removed(verdict(&ps, None, "Movie.2020.2160p.WEB-DL.x265-GRP")), None);
    }

    #[test]
    fn a_size_or_a_word_refuses_for_every_profile() {
        let (a, b) = (profile(1), profile(2));
        let subject = Subject { kind: MainKind::Radarr, profiles: vec![&a, &b], file: None };
        let title = "Movie.2020.1080p.BluRay.x264-GRP";
        let parsed = quality::parse(title, MainKind::Radarr);
        let release = Release { title, size: 0, parsed: &parsed, facts: &Facts::default() };
        let ask = |size, words| judge(&subject, &formats(), &release, Bounds { size, words });
        assert_eq!(ask(Ok(true), Ok(false)), Verdict::Remove { rule: Rule::SizeLimit, profile: 1 });
        assert_eq!(ask(Ok(false), Ok(true)), Verdict::Remove { rule: Rule::ReleaseProfile, profile: 1 });
        // One rule that is sure is enough; one that is not keeps an otherwise wanted release unsure.
        assert_eq!(ask(Err(SizeDoubt::Runtime), Ok(true)), Verdict::Remove { rule: Rule::ReleaseProfile, profile: 1 });
        assert_eq!(ask(Err(SizeDoubt::Runtime), Ok(false)), Verdict::Keep { unsure: true });
        assert_eq!(ask(Ok(false), Err(WordsDoubt::Indexer)), Verdict::Keep { unsure: true });
        assert_eq!(ask(Ok(false), Ok(false)), Verdict::Keep { unsure: false });
    }

    #[test]
    fn several_profiles_must_all_reject() {
        let hd = profile(1);
        let mut any: QualityProfile = profile(2);
        for item in &mut any.items {
            item.allowed = true;
            for m in &mut item.items {
                m.allowed = true;
            }
        }
        let t = "Movie.2020.720p.BluRay.x264-GRP";
        assert_eq!(removed(verdict(&[&hd], None, t)), Some(Rule::QualityNotAllowed));
        assert_eq!(removed(verdict(&[&hd, &any], None, t)), None);
        assert_eq!(verdict(&[], None, t), Verdict::Keep { unsure: true });
        // a profile that cannot place the quality is unsure, but one that surely wants the release
        // keeps it for sure, in any order
        let mut unlisted = profile(3);
        unlisted.items.retain(|i| i.quality.as_ref().is_none_or(|q| q.name != "Bluray-720p"));
        assert_eq!(verdict(&[&unlisted], None, t), Verdict::Keep { unsure: true });
        assert_eq!(verdict(&[&unlisted, &any], None, t), Verdict::Keep { unsure: false });
        assert_eq!(verdict(&[&any, &unlisted], None, t), Verdict::Keep { unsure: false });
        // unsure and rejecting: kept, unsure
        assert_eq!(verdict(&[&hd, &unlisted], None, t), Verdict::Keep { unsure: true });
    }

    #[test]
    fn a_first_release_does_not_replace_a_revision_the_arr_prefers() {
        // Probed (spec §13 P12): Radarr and Sonarr answer a first release of the file's own quality
        // with "Existing file on disk is of equal or higher revision: v2" whatever it scores,
        // unless "Propers and Repacks" is "Do not Prefer".
        let p = profile(1);
        let ps = [&p];
        let proper = FileEvidence { revised: true, ..evidence("Bluray-1080p", 0, true) };
        let facts = |prefers| FileFacts::of(&proper, prefers).unwrap();
        let (held, unknown, ignored) = (facts(Some(true)), facts(None), facts(Some(false)));
        assert_eq!(
            (held.revision, unknown.revision, ignored.revision),
            (FileRevision::Held, FileRevision::Unknown, FileRevision::First)
        );
        // A first release of the same quality with the better score: refused only when held.
        let better = "Movie.2020.1080p.BluRay.x265-GRP";
        assert_eq!(removed(verdict(&ps, Some(&held), better)), Some(Rule::NotAnUpgrade));
        assert_eq!(verdict(&ps, Some(&unknown), better), Verdict::Keep { unsure: true });
        assert_eq!(verdict(&ps, Some(&ignored), better), Verdict::Keep { unsure: false });
        // A release that is a revision itself may be the *arr's upgrade, and a better quality is one.
        assert_eq!(removed(verdict(&ps, Some(&held), "Movie.2020.PROPER.1080p.BluRay.x265-GRP")), None);
        assert_eq!(removed(verdict(&ps, Some(&held), "Movie.2020.1080p.Remux.AVC-GRP")), None);
        // A file that is no revision is judged by the score, whatever the *arr prefers.
        let first = FileFacts::of(&evidence("Bluray-1080p", 0, true), Some(true)).unwrap();
        assert_eq!(first.revision, FileRevision::First);
        assert_eq!(verdict(&ps, Some(&first), better), Verdict::Keep { unsure: false });
    }

    #[test]
    fn a_revision_may_replace_a_file_at_its_cutoff() {
        // Probed (spec §13 P17): at the cutoff Radarr and Sonarr still take a PROPER or REPACK of the
        // file's own quality, whatever it scores, unless "Propers and Repacks" is "Do not Prefer".
        let p = profile(1);
        let ps = [&p];
        let facts = |revised, prefers| {
            FileFacts::of(&FileEvidence { revised, ..evidence("Bluray-1080p", 120, false) }, prefers).unwrap()
        };
        let kept = Verdict::Keep { unsure: true };
        let gone = Verdict::Remove { rule: Rule::NotAnUpgrade, profile: 1 };
        // (the file is a revision itself, what the *arr prefers, what becomes of a PROPER); beside a
        // PROPER file the *arr takes only a higher one (REAL), which the filter does not tell apart.
        let table = [
            (false, Some(true), kept),
            (false, None, kept),
            (false, Some(false), gone),
            (true, Some(true), kept),
            (true, None, kept),
            (true, Some(false), gone),
        ];
        for (revised, prefers, want) in table {
            let met = facts(revised, prefers);
            for tag in ["PROPER", "REPACK", "REAL.PROPER"] {
                let title = format!("Movie.2020.{tag}.1080p.BluRay.x264-GRP");
                assert_eq!(verdict(&ps, Some(&met), &title), want, "{tag} {revised} {prefers:?}");
            }
            // Everything else stays refused: a first release however it scores, and a revision of a
            // better or a lower quality.
            for title in [
                "Movie.2020.1080p.BluRay.x265-GRP",
                "Movie.2020.1080p.Remux.AVC-GRP",
                "Movie.2020.PROPER.1080p.Remux.AVC-GRP",
                "Movie.2020.PROPER.1080p.WEB-DL.x264-GRP",
            ] {
                assert_eq!(verdict(&ps, Some(&met), title), gone, "{title} {revised} {prefers:?}");
            }
        }
        // A revision whose quality predatarr cannot read may be of the file's.
        let met = facts(false, Some(true));
        assert_eq!(verdict(&ps, Some(&met), "Movie.2020.PROPER.1080p.x264-GRP"), kept);
        assert_eq!(verdict(&ps, Some(&met), "Movie.2020.1080p.x264-GRP"), gone);
        // Without upgrades in the profile nothing replaces a file.
        let mut frozen = profile(1);
        frozen.upgrade_allowed = false;
        assert_eq!(verdict(&[&frozen], Some(&met), "Movie.2020.PROPER.1080p.BluRay.x264-GRP"), gone);
    }

    #[test]
    fn doubts_say_which_rule_could_not_decide() {
        let p = profile(1);
        let answer = |file: Option<&FileFacts>, title: &str| {
            let subject = Subject { kind: MainKind::Radarr, profiles: vec![&p], file };
            let parsed = quality::parse(title, MainKind::Radarr);
            let r = Release { title, size: 0, parsed: &parsed, facts: &Facts::default() };
            each(&subject, &formats().evaluate(&r), &parsed, Bounds::default()).remove(0).2
        };
        let doubt = |quality, score, upgrade| Err(Doubt { quality, score, upgrade, ..Doubt::default() });
        // unknown quality; the group format (score -100) fails: no word of the title is its group
        assert_eq!(answer(None, "Movie.2020.WEB.HEVC"), doubt(Some(QualityDoubt::Unparsed), false, None));
        // ... but a bracket might hold one, and the score stays open
        assert_eq!(answer(None, "[Group][Second] Movie 2020 XviD"), doubt(Some(QualityDoubt::Unparsed), true, None));
        assert_eq!(answer(None, "Movie.2020.2160p.WEB-DL.x265-GRP"), doubt(Some(QualityDoubt::NotListed), false, None));
        assert_eq!(answer(None, "Movie.2020.1080p.BluRay.x264-GRP"), doubt(None, false, None));
        let low = file("Bluray-1080p", 0, true);
        let proper = "Movie.2020.PROPER.1080p.BluRay.x264-GRP";
        assert_eq!(answer(Some(&low), proper), doubt(None, false, Some(UpgradeDoubt::Revision)));
        let odd = file("Bluray-576p", 0, true);
        assert_eq!(
            answer(Some(&odd), "Movie.2020.1080p.BluRay.x264-GRP"),
            doubt(None, false, Some(UpgradeDoubt::FileQuality))
        );
        let unparsed = answer(Some(&low), "Movie.2020.WEB.HEVC-GRP");
        assert_eq!(unparsed.unwrap_err().upgrade, Some(UpgradeDoubt::ReleaseQuality));
    }

    #[test]
    fn upgrade_rule() {
        let p = profile(1);
        let ps = [&p];
        let web = "Movie.2020.1080p.WEB-DL.x264-GRP";
        let bluray = "Movie.2020.1080p.BluRay.x264-GRP";
        let bluray_x265 = "Movie.2020.1080p.BluRay.x265-GRP";
        // cutoff met (quality and score): nothing is an upgrade
        let met = file("Bluray-1080p", 120, false);
        assert_eq!(removed(verdict(&ps, Some(&met), "Movie.2020.1080p.Remux.AVC-GRP")), Some(Rule::NotAnUpgrade));
        // below the cutoff: lower quality refused, better kept
        let low = file("Bluray-1080p", 0, true);
        assert_eq!(removed(verdict(&ps, Some(&low), web)), Some(Rule::NotAnUpgrade));
        assert_eq!(removed(verdict(&ps, Some(&low), "Movie.2020.1080p.Remux.AVC-GRP")), None);
        // equal quality: needs score + minUpgradeFormatScore
        assert_eq!(removed(verdict(&ps, Some(&low), bluray)), Some(Rule::NotAnUpgrade));
        assert_eq!(removed(verdict(&ps, Some(&low), bluray_x265)), None);
        // ... unless it is a proper
        assert_eq!(removed(verdict(&ps, Some(&low), "Movie.2020.PROPER.1080p.BluRay.x264-GRP")), None);
        // quality cutoff met but score below cutoffFormatScore: still upgradable
        let score_low = file("Bluray-1080p", 40, false);
        assert_eq!(removed(verdict(&ps, Some(&score_low), bluray_x265)), None);
        // a file whose score the *arr did not report gives no facts, so R3 cannot apply
        let unscored = FileEvidence { scored: false, ..evidence("Bluray-1080p", 120, false) };
        assert_eq!(FileFacts::of(&unscored, None), None);
        // upgrades switched off in the profile
        let mut frozen = profile(1);
        frozen.upgrade_allowed = false;
        assert_eq!(
            removed(verdict(&[&frozen], Some(&low), "Movie.2020.1080p.Remux.AVC-GRP")),
            Some(Rule::NotAnUpgrade)
        );
    }
}
