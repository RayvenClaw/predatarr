//! "Is a fix out there?" (SPEC §6.4): ask the *arr which releases it finds for
//! an item and judge them against the item's target, without grabbing any.
//!
//! The judging is the download-queue check (`queue::verify`): a release shows
//! no mediaInfo and no subtitles, so its audio counts only through the
//! languages in its name, and a release that cannot show is "unverifiable".

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use reqwest::Method;
use serde_json::{Value, json};

use super::sync::{self, Meta, SyncError};
use super::{Deps, Resolved, Resolver, SeriesType};
use crate::arr::models::Release;
use crate::arr::{ArrError, works};
use crate::db::hunts;
use crate::db::items::ItemRow;
use crate::db::library::{self as db, InstanceRow};
use crate::db::probes as checks;
use crate::lang::Lang;
use crate::queue::verify::{self, Decision, Subject, Verdict};
use crate::rules::FileEvidence;
use crate::settings::InstanceSettings;

/// Releases examined per check; the rest are counted but not judged.
pub const MAX_JUDGED: usize = 1000;
/// Longest guid sent back to the *arr.
const MAX_GUID: usize = 2000;
/// Most common rejection reasons kept.
const TOP_REJECTIONS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckVerdict {
    /// A release exists that would fix the item and the *arr would grab it.
    Fixable,
    /// Releases that would fix it exist, but the *arr rejects every one.
    Rejected,
    /// The *arr found releases, none of which would improve the item.
    NothingBetter,
    /// The *arr found no releases at all.
    NoReleases,
    /// Some releases might fix it, but their names do not say.
    Unverifiable,
}

impl CheckVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fixable => "fixable",
            Self::Rejected => "rejected",
            Self::NothingBetter => "nothing_better",
            Self::NoReleases => "no_releases",
            Self::Unverifiable => "unverifiable",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "fixable" => Self::Fixable,
            "rejected" => Self::Rejected,
            "nothing_better" => Self::NothingBetter,
            "no_releases" => Self::NoReleases,
            "unverifiable" => Self::Unverifiable,
            _ => return None,
        })
    }

    /// A search would find nothing it can use.
    pub fn futile(self) -> bool {
        matches!(self, Self::Rejected | Self::NothingBetter | Self::NoReleases)
    }
}

/// One release, as shown to the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ReleaseBrief {
    pub title: String,
    pub indexer: Option<String>,
    pub quality: String,
    pub languages: Vec<String>,
    pub size: i64,
    pub custom_format_score: i64,
    /// The *arr would not grab it.
    pub rejected: bool,
    pub rejections: Vec<String>,
    /// What it would improve: `fills_missing`, `audio_language`, `subtitles`, `quality`.
    pub improves: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct RejectionCount {
    pub reason: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub verdict: CheckVerdict,
    pub total: i64,
    pub better: i64,
    pub grabbable: i64,
    pub unverifiable: i64,
    /// The best fixing release: one the *arr would grab if there is any.
    pub best: Option<ReleaseBrief>,
    /// How the *arr names `best`, when it would grab it.
    pub offer: Option<Offer>,
    /// Why the *arr rejects the fixing releases, most common first.
    pub rejections: Vec<RejectionCount>,
}

/// What the *arr needs to grab a release it listed. It forgets the list after [`OFFER_SECS`], so
/// this is kept in memory only; a guid may be an indexer's own link and is never shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub guid: String,
    pub indexer_id: i64,
}

/// Radarr and Sonarr remember what an interactive search found for 30 minutes. A minute less, so
/// that what is offered is still there.
pub const OFFER_SECS: i64 = 29 * 60;

/// What is stored with a check besides its counts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub best: Option<ReleaseBrief>,
    #[serde(default)]
    pub rejections: Vec<RejectionCount>,
}

fn brief(r: &Release, verdict: &Verdict) -> ReleaseBrief {
    let evidence = r.evidence();
    ReleaseBrief {
        title: r.title.clone().unwrap_or_default().chars().take(300).collect(),
        indexer: r.indexer.clone().filter(|i| !i.is_empty()).map(|i| i.chars().take(100).collect()),
        quality: evidence.quality.name,
        languages: r.language_names(),
        size: evidence.size,
        custom_format_score: evidence.cf_score,
        rejected: r.rejected,
        rejections: r.rejection_texts().into_iter().take(5).collect(),
        improves: verdict.improves.clone(),
    }
}

/// Sort key for "best": custom-format score, then resolution, then size.
fn rank(r: &Release) -> (i64, u32, i64) {
    let e = r.evidence();
    (e.cf_score, e.quality.resolution, e.size)
}

/// Judge `releases` for an item whose file is `current` (`None`: it has none).
pub fn analyse(subject: &Subject<'_>, current: Option<&FileEvidence>, releases: &[Release]) -> Analysis {
    let total = releases.len() as i64;
    let mut better: Vec<(&Release, Verdict)> = Vec::new();
    let mut unverifiable = 0;
    for r in releases.iter().take(MAX_JUDGED) {
        let verdict = verify::verify(subject, current, &r.evidence());
        match verdict.decision {
            Decision::Better => better.push((r, verdict)),
            Decision::Unverifiable => unverifiable += 1,
            Decision::NotBetter => {}
        }
    }
    let grabbable = better.iter().filter(|(r, _)| !r.rejected).count() as i64;

    let mut reasons: HashMap<String, i64> = HashMap::new();
    for (r, _) in better.iter().filter(|(r, _)| r.rejected) {
        for reason in r.rejection_texts() {
            *reasons.entry(reason).or_default() += 1;
        }
    }
    let mut rejections: Vec<RejectionCount> =
        reasons.into_iter().map(|(reason, count)| RejectionCount { reason, count }).collect();
    rejections.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.reason.cmp(&b.reason)));
    rejections.truncate(TOP_REJECTIONS);

    let pick =
        |want_rejected: bool| better.iter().filter(|(r, _)| r.rejected == want_rejected).max_by_key(|(r, _)| rank(r));
    let (good, refused) = (pick(false), pick(true));
    let offer = good.and_then(|(r, _)| {
        let guid = r.guid.clone().filter(|g| !g.is_empty() && g.len() <= MAX_GUID)?;
        (r.indexer_id > 0).then_some(Offer { guid, indexer_id: r.indexer_id })
    });
    let best = good.or(refused).map(|(r, v)| brief(r, v));

    let verdict = if total == 0 {
        CheckVerdict::NoReleases
    } else if grabbable > 0 {
        CheckVerdict::Fixable
    } else if !better.is_empty() {
        CheckVerdict::Rejected
    } else if unverifiable > 0 {
        CheckVerdict::Unverifiable
    } else {
        CheckVerdict::NothingBetter
    };
    Analysis {
        verdict,
        total,
        better: better.len() as i64,
        grabbable,
        unverifiable,
        best,
        offer,
        rejections: if grabbable > 0 { vec![] } else { rejections },
    }
}

// --- running a check --------------------------------------------------------------

/// What a search for releases answers: the list, which Chaptarr wraps with what it left out.
#[derive(Deserialize)]
#[serde(untagged)]
enum Found {
    List(Vec<Value>),
    Wrapped { releases: Vec<Value> },
}

impl Found {
    fn list(self) -> Vec<Value> {
        match self {
            Self::List(l) | Self::Wrapped { releases: l } => l,
        }
    }
}

/// Largest `/release` answer read.
const RELEASE_BODY_CAP: usize = 32 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    /// The item has no violation to fix.
    #[error("the item has nothing to fix")]
    NothingToFix,
    /// No target applies to the item.
    #[error("the item has no target")]
    NoTarget,
    #[error("the stored file data is unreadable")]
    Unreadable,
    /// The hourly or daily search cap is spent.
    #[error("the search caps are spent")]
    CapReached,
    #[error(transparent)]
    Sync(#[from] SyncError),
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
}

impl From<ArrError> for CheckError {
    fn from(e: ArrError) -> Self {
        Self::Sync(e.into())
    }
}

/// The checks that need no *arr request: the item has a violation and a target,
/// and the search caps have room. Fails fast, before a background check starts.
pub async fn precheck(deps: &Deps, inst: &InstanceRow, item: &ItemRow, now: i64) -> Result<(), CheckError> {
    if item.kinds == 0 {
        return Err(CheckError::NothingToFix);
    }
    let tags: Vec<i64> = serde_json::from_str(&item.tags_json).unwrap_or_default();
    let resolver = Resolver::load(&deps.db, inst.id).await?;
    if !matches!(resolver.resolve(&tags, SeriesType::of(item.series_type.as_deref())), Resolved::Target(..)) {
        return Err(CheckError::NoTarget);
    }
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let hour = hunts::units_since(&deps.db, inst.id, now - 3600).await?;
    let day = hunts::units_since(&deps.db, inst.id, now - 86_400).await?;
    if i64::from(settings.hourly_search_cap) - hour <= 0 || i64::from(settings.daily_search_cap) - day <= 0 {
        return Err(CheckError::CapReached);
    }
    Ok(())
}

/// Search units left under the hourly and daily caps: what a batch of checks may still spend.
pub async fn room(deps: &Deps, inst: &InstanceRow, now: i64) -> Result<i64, sqlx::Error> {
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let hour = hunts::units_since(&deps.db, inst.id, now - 3600).await?;
    let day = hunts::units_since(&deps.db, inst.id, now - 86_400).await?;
    Ok((i64::from(settings.hourly_search_cap) - hour).min(i64::from(settings.daily_search_cap) - day).max(0))
}

/// Ask the *arr for the item's releases, judge them, and store the result. The
/// check costs about one search at the indexers, so it counts against the caps
/// and is never retried. Returns how to take the best release, when the *arr would grab one.
pub async fn check_item(
    deps: &Deps,
    inst: &InstanceRow,
    item: &ItemRow,
    now: i64,
) -> Result<Option<Offer>, CheckError> {
    precheck(deps, inst, item, now).await?;
    let tags: Vec<i64> = serde_json::from_str(&item.tags_json).unwrap_or_default();
    let resolver = Resolver::load(&deps.db, inst.id).await?;
    let Resolved::Target(_, target) = resolver.resolve(&tags, SeriesType::of(item.series_type.as_deref())) else {
        return Err(CheckError::NoTarget);
    };
    let current: Option<FileEvidence> = match item.file_json.as_deref() {
        Some(j) => Some(serde_json::from_str(j).map_err(|_| CheckError::Unreadable)?),
        None => None,
    };

    let client = sync::client_for(deps, inst)?;
    let key = match (client.kind.movies(), works::Names::of(client.kind)) {
        (true, _) => "movieId",
        (false, None) => "episodeId",
        (false, Some(names)) => names.part_id,
    };
    // A check must ask the indexers, not the proxy's cache of an earlier search.
    let (movies, series) = if client.kind.movies() {
        (vec![item.arr_id], Vec::new())
    } else {
        (Vec::new(), item.series_arr_id.into_iter().collect())
    };
    crate::indexers::purge::purge_for_search(&deps.db, &client, inst.id, &movies, &series).await;
    let sent = client.get_once::<Found>("/api/v3/release", &[(key, item.arr_id.to_string())], RELEASE_BODY_CAP).await;
    // The *arr queried its indexers unless it was never reached.
    if !matches!(&sent, Err(ArrError::Unreachable(_) | ArrError::Auth(_) | ArrError::Redirect | ArrError::Forbidden(_)))
    {
        checks::record_search(&deps.db, inst.id, item.id, now).await?;
    }
    let mut skipped = 0;
    let releases: Vec<Release> = sync::parse_each(sent?.list(), Release::valid, &mut skipped);

    let meta = Meta::from_cache(db::get_cache(&deps.db, inst.id).await?.as_ref());
    let profile = item.quality_profile_id.and_then(|id| meta.profiles.iter().find(|p| p.id == id));
    let original = item.original_lang.as_deref().and_then(Lang::parse);
    let a = analyse(&Subject { target, original, profile }, current.as_ref(), &releases);

    let row = checks::CheckRow {
        item_id: item.id,
        checked_at: now,
        file_id: current.as_ref().map_or(0, |f| f.file_id),
        verdict: a.verdict.as_str().to_owned(),
        total: a.total,
        better: a.better,
        grabbable: a.grabbable,
        unverifiable: a.unverifiable,
        detail_json: serde_json::to_string(&Detail { best: a.best, rejections: a.rejections }).unwrap_or_default(),
    };
    checks::put(&deps.db, &row).await?;
    Ok(a.offer)
}

#[derive(Debug, thiserror::Error)]
pub enum TakeError {
    /// No check found one, it is too long ago, or the *arr has forgotten it.
    #[error("the release is no longer on offer")]
    Gone,
    /// The item is being searched, or a download for it is on its way.
    #[error("the item is already being fetched")]
    Busy,
    /// A sync or scan holds the instance.
    #[error("the instance is busy")]
    InstanceBusy,
    /// The *arr knows the release but could not grab it: the indexer or the download client refused.
    #[error("the *arr could not grab the release")]
    Refused,
    #[error(transparent)]
    Sync(#[from] SyncError),
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
}

/// Have the *arr grab the release a check of the item found (`POST /api/v3/release`), and follow the
/// download like that of a search. The caller holds the instance's lock, so no history is read between
/// the grab and its record. Never retried.
pub async fn take(deps: &Deps, inst: &InstanceRow, item: i64, offer: &Offer, now: i64) -> Result<i64, TakeError> {
    if hunts::is_tracked(&deps.db, item).await? {
        return Err(TakeError::Busy);
    }
    let client = sync::client_for(deps, inst)?;
    let body = json!({ "guid": offer.guid, "indexerId": offer.indexer_id });
    let sent = client.write(Method::POST, "/api/v3/release", &body).await;
    match sent {
        Ok((200..300, _)) => {}
        Ok((404, _)) => return Err(TakeError::Gone),
        // A gateway in front of the *arr gave up on it: whether it grabbed is not known.
        Err(e @ ArrError::Status(502..=504)) => return Err(TakeError::Sync(e.into())),
        Ok(_) | Err(ArrError::Status(_)) => return Err(TakeError::Refused),
        Err(e) => return Err(TakeError::Sync(e.into())),
    }
    Ok(hunts::record_taken(&deps.db, inst.id, item, now, crate::now()).await?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::lang::Lang;
    use crate::rules::{QualityInfo, TargetDef};

    fn target() -> TargetDef {
        serde_json::from_value(json!({
            "name": "German",
            "accept": [{ "audio": { "any_of": ["deu"] } }],
            "quality": { "use_arr_cutoff": false, "min_resolution": null }
        }))
        .unwrap()
    }

    fn subject(target: &TargetDef) -> Subject<'_> {
        Subject { target, original: Lang::parse("eng"), profile: None }
    }

    fn english_file() -> FileEvidence {
        FileEvidence {
            audio: Some(crate::lang::parse_track_list("eng")),
            quality: QualityInfo { name: "WEBDL-1080p".into(), resolution: 1080, source: "web".into() },
            ..FileEvidence::default()
        }
    }

    fn release(title: &str, languages: &[&str], rejected: bool, reasons: &[&str], score: i64) -> Release {
        serde_json::from_value(json!({
            "title": title, "indexer": "NZBdemo", "size": 4_000_000_000i64,
            "quality": { "quality": { "id": 3, "name": "WEBDL-1080p", "source": "web", "resolution": 1080 } },
            "languages": languages.iter().map(|l| json!({ "id": 1, "name": l })).collect::<Vec<_>>(),
            "customFormatScore": score,
            "rejected": rejected, "rejections": reasons,
        }))
        .unwrap()
    }

    #[test]
    fn a_grabbable_release_that_fixes_the_item() {
        let t = target();
        let cur = english_file();
        let rs = [
            release("Movie.2020.GERMAN.DL.1080p", &["German", "English"], false, &[], 100),
            release("Movie.2020.1080p", &["English"], false, &[], 0),
            release("Movie.2020.GERMAN.720p", &["German"], true, &["Not an upgrade for existing movie file"], 50),
        ];
        let a = analyse(&subject(&t), Some(&cur), &rs);
        assert_eq!(a.verdict, CheckVerdict::Fixable);
        assert_eq!((a.total, a.better, a.grabbable), (3, 2, 1));
        let best = a.best.unwrap();
        assert_eq!(best.title, "Movie.2020.GERMAN.DL.1080p");
        assert!(!best.rejected && best.improves == ["audio_language"]);
        assert!(a.rejections.is_empty(), "nothing to explain when a fix can be grabbed");
    }

    #[test]
    fn fixing_releases_that_the_arr_rejects() {
        let t = target();
        let cur = english_file();
        let rs = [
            release("A.GERMAN", &["German"], true, &["Not an upgrade for existing movie file", "Delay"], 0),
            release("B.GERMAN", &["German"], true, &["Not an upgrade for existing movie file"], 10),
            release("C.ENGLISH", &["English"], false, &[], 0),
        ];
        let a = analyse(&subject(&t), Some(&cur), &rs);
        assert_eq!(a.verdict, CheckVerdict::Rejected);
        assert_eq!((a.better, a.grabbable), (2, 0));
        assert_eq!(a.best.as_ref().map(|b| b.title.as_str()), Some("B.GERMAN"));
        assert!(a.best.unwrap().rejected);
        assert_eq!(
            a.rejections,
            [
                RejectionCount { reason: "Not an upgrade for existing movie file".into(), count: 2 },
                RejectionCount { reason: "Delay".into(), count: 1 },
            ]
        );
    }

    #[test]
    fn nothing_better_nothing_found_and_unverifiable() {
        let t = target();
        let cur = english_file();
        let none = analyse(&subject(&t), Some(&cur), &[]);
        assert_eq!((none.verdict, none.total), (CheckVerdict::NoReleases, 0));

        let english_only = analyse(&subject(&t), Some(&cur), &[release("x", &["English"], false, &[], 0)]);
        assert_eq!(english_only.verdict, CheckVerdict::NothingBetter);

        // A release that names no language could be German or not.
        let unlabeled = analyse(&subject(&t), Some(&cur), &[release("y", &[], false, &[], 0)]);
        assert_eq!(unlabeled.verdict, CheckVerdict::Unverifiable);
        assert_eq!((unlabeled.better, unlabeled.unverifiable), (0, 1));
        assert!(!unlabeled.verdict.futile());
    }

    #[test]
    fn a_missing_file_is_filled_by_any_grabbable_release() {
        let t = target();
        let a = analyse(&subject(&t), None, &[release("z", &["German"], false, &[], 0)]);
        assert_eq!(a.verdict, CheckVerdict::Fixable);
        assert_eq!(a.best.unwrap().improves, ["fills_missing"]);
    }

    #[test]
    fn verdict_names_round_trip() {
        for v in [
            CheckVerdict::Fixable,
            CheckVerdict::Rejected,
            CheckVerdict::NothingBetter,
            CheckVerdict::NoReleases,
            CheckVerdict::Unverifiable,
        ] {
            assert_eq!(CheckVerdict::parse(v.as_str()), Some(v));
        }
        assert_eq!(CheckVerdict::parse("maybe"), None);
        assert!(CheckVerdict::Rejected.futile() && !CheckVerdict::Fixable.futile());
    }
}
