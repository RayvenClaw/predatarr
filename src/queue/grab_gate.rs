//! Refuse a grab that cannot improve its item, before any bytes are fetched (opt-in,
//! docs/specs/queue-automation.md §11). The same verdict the queue engine gives a download in
//! progress, from what predatarr itself reads in the release name. Only a sure "no": anything it
//! cannot tell (no item, an unparsed or unlisted quality, a revision, unknown audio that might be
//! wanted) lets the grab through.

use sqlx::SqlitePool;

use super::verify::{self, Decision, Subject};
use crate::arr::ArrKind;
use crate::db::library as lib;
use crate::db::queue as qdb;
use crate::filter::facts;
use crate::filter::quality;
use crate::hunt::sync::Meta;
use crate::hunt::{Resolved, Resolver, SeriesType};
use crate::lang::Lang;
use crate::rules::{FileEvidence, QualityInfo};
use crate::titles::index::{Ctx as TitleCtx, MediaKind, TitleIndex, Verdict as TitleVerdict};
use crate::titles::normalize::Scratch;

/// Most episodes of one release judged; a bigger pack is let through.
const MAX_EPISODES: usize = 500;

/// Why the grab is refused (a fixed code for the request log), or `None` to let it through.
pub async fn refuse(
    db: &SqlitePool,
    index: &TitleIndex,
    instance_id: i64,
    kind: ArrKind,
    title: &str,
) -> Result<Option<&'static str>, sqlx::Error> {
    let TitleVerdict::Own { item } =
        index.find(instance_id, title, TitleCtx { searched: None }, &mut Scratch::default())
    else {
        return Ok(None);
    };
    let data = index.item(item);
    let arr_id: Option<i64> = sqlx::query_scalar("SELECT arr_id FROM media_title WHERE id = ?")
        .bind(data.media_id)
        .fetch_optional(db)
        .await?;
    let Some(arr_id) = arr_id else { return Ok(None) };
    let parsed = quality::parse(title, kind);
    // A PROPER or REPACK may be the *arr's revision upgrade.
    let Some(q) = parsed.quality.filter(|_| !parsed.revised) else { return Ok(None) };
    let candidate = FileEvidence {
        release_name: Some(title.to_owned()),
        quality: QualityInfo { name: q.name(kind).to_owned(), resolution: 0, source: String::new() },
        // The *arr scores it; predatarr cannot, so it reads it as high as can be: a score never
        // makes a grab look worse than it is.
        cf_score: i64::MAX / 4,
        ..FileEvidence::default()
    };
    let items: Vec<(&'static str, i64)> = match (kind, data.kind) {
        (ArrKind::Radarr, MediaKind::Movie) => vec![("movie", arr_id)],
        (ArrKind::Sonarr, MediaKind::Series) => {
            let Some(ep) = facts::episodes(title) else { return Ok(None) };
            let Some(season) = ep.season else { return Ok(None) };
            let ids: Vec<i64> = if ep.full_season || ep.numbers.is_empty() {
                sqlx::query_scalar(
                    "SELECT arr_id FROM item WHERE instance_id = ? AND kind = 'episode' AND series_arr_id = ? AND season = ?",
                )
                .bind(instance_id)
                .bind(arr_id)
                .bind(i64::from(season))
                .fetch_all(db)
                .await?
            } else {
                let mut ids = Vec::new();
                for n in &ep.numbers {
                    let id: Option<i64> = sqlx::query_scalar(
                        "SELECT arr_id FROM item WHERE instance_id = ? AND kind = 'episode' AND series_arr_id = ?
                           AND season = ? AND episode = ?",
                    )
                    .bind(instance_id)
                    .bind(arr_id)
                    .bind(i64::from(season))
                    .bind(i64::from(*n))
                    .fetch_optional(db)
                    .await?;
                    let Some(id) = id else { return Ok(None) };
                    ids.push(id);
                }
                ids
            };
            if ids.is_empty() || ids.len() > MAX_EPISODES {
                return Ok(None);
            }
            ids.into_iter().map(|id| ("episode", id)).collect()
        }
        _ => return Ok(None),
    };
    let resolver = Resolver::load(db, instance_id).await?;
    let meta = Meta::from_cache(lib::get_cache(db, instance_id).await?.as_ref());
    for (item_kind, id) in items {
        let Some(item) = qdb::item_facts(db, instance_id, item_kind, id).await? else { return Ok(None) };
        let tags: Vec<i64> = serde_json::from_str(&item.tags_json).unwrap_or_default();
        let Resolved::Target(_, target) = resolver.resolve(&tags, SeriesType::of(item.series_type.as_deref())) else {
            return Ok(None);
        };
        // An item without a file is filled by any grab.
        let Some(current) = item.file_json.as_deref().and_then(|j| serde_json::from_str::<FileEvidence>(j).ok()) else {
            return Ok(None);
        };
        let Some(profile) = item.quality_profile_id.and_then(|p| meta.profiles.iter().find(|x| x.id == p)) else {
            return Ok(None);
        };
        // A quality the profile does not list cannot be ranked.
        if profile.place(&candidate.quality.name).is_none() || profile.place(&current.quality.name).is_none() {
            return Ok(None);
        }
        let original = item.original_lang.as_deref().and_then(Lang::parse);
        let v = verify::verify(&Subject { target, original, profile: Some(profile) }, Some(&current), &candidate);
        if v.decision != Decision::NotBetter || v.arr_upgrade {
            return Ok(None);
        }
    }
    Ok(Some("grab_not_an_upgrade"))
}
