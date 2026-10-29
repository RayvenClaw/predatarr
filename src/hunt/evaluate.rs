//! Re-evaluate every item of an instance and store the findings (SPEC §4.2, §6.2).

use super::preflight::Preflight;
use super::sync::Meta;
use super::{Deps, Resolved, Resolver, SeriesType};
use crate::BoxError;
use crate::db::library::{self as db, EvalRow, FindingRecord};
use crate::db::outcomes::Cause;
use crate::lang::Lang;
use crate::rules::{self, Facts, FileEvidence, Finding, Policy};
use crate::settings::InstanceSettings;

/// Evaluate all items of `instance_id` after its library was read. Callers hold the instance's
/// eval lock.
pub async fn instance(deps: &Deps, instance_id: i64) -> Result<usize, BoxError> {
    run(deps, instance_id, None, Cause::Library).await
}

/// Evaluate all items of `instance_id` after only the rules changed: what turns ok was not fixed,
/// and the outcome statistics must not count it. Callers hold the instance's eval lock.
pub async fn reassess(deps: &Deps, instance_id: i64) -> Result<usize, BoxError> {
    run(deps, instance_id, None, Cause::Policy).await
}

/// Evaluate only `item_ids`, after a refetch of just those: reading and judging a whole library
/// for a handful of changed items kept the database busy for seconds, as often as downloads were
/// imported. Callers hold the instance's eval lock.
pub async fn items(deps: &Deps, instance_id: i64, item_ids: &[i64]) -> Result<usize, BoxError> {
    run(deps, instance_id, Some(item_ids), Cause::Library).await
}

async fn run(deps: &Deps, instance_id: i64, scope: Option<&[i64]>, cause: Cause) -> Result<usize, BoxError> {
    let Some(inst) = db::get_instance(&deps.db, instance_id).await? else { return Ok(0) };
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let policy = Policy { monitored_only: settings.monitored_only, skip_unreleased: settings.skip_unreleased };
    let resolver = Resolver::load(&deps.db, instance_id).await?;
    let meta = Meta::from_cache(db::get_cache(&deps.db, instance_id).await?.as_ref());
    let rows = match scope {
        None => db::eval_rows(&deps.db, instance_id).await?,
        Some(ids) => db::eval_rows_for(&deps.db, ids).await?,
    };
    let kind = inst.kind.clone();
    // CPU-bound; 200 000 items must stay well under a second (SPEC §7.7).
    let findings =
        tokio::task::spawn_blocking(move || compute(&rows, &resolver, &Preflight::new(&meta).for_kind(&kind), policy))
            .await?;
    let n = findings.len();
    let now = crate::now();
    match scope {
        None => db::write_findings(&deps.db, instance_id, &findings, now, cause).await?,
        Some(ids) => db::write_findings_for(&deps.db, instance_id, ids, &findings, now).await?,
    }
    if let Err(e) = crate::db::history::snapshot(&deps.db, instance_id, now).await {
        tracing::warn!(instance = instance_id, error = %e, "recording the history snapshot failed");
    }
    Ok(n)
}

pub fn compute(rows: &[EvalRow], resolver: &Resolver, preflight: &Preflight, policy: Policy) -> Vec<FindingRecord> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let tags: Vec<i64> = serde_json::from_str(&row.tags_json).unwrap_or_default();
        let file: Option<FileEvidence> = match row.file_json.as_deref().map(serde_json::from_str) {
            None => None,
            Some(Ok(f)) => Some(f),
            Some(Err(e)) => {
                tracing::warn!(item = row.id, error = %e, "stored file evidence is unreadable; item skipped");
                continue;
            }
        };
        let original = row.original_lang.as_deref().and_then(Lang::parse);
        let facts = Facts { monitored: row.monitored, available: row.available, original, file: file.as_ref() };
        let (target_id, finding, target) = match resolver.resolve(&tags, SeriesType::of(row.series_type.as_deref())) {
            Resolved::Target(id, def) => (Some(id), rules::evaluate(Some(def), &facts, policy), Some(def)),
            Resolved::Excluded => (None, rules::evaluate(None, &facts, policy), None),
            Resolved::Unassigned => (None, Finding::excluded("no_target"), None),
        };
        let (blocked, warnings) = match target {
            Some(t) => (
                preflight.blocked(&finding, row.quality_profile_id, t, original, file.as_ref()),
                preflight.warnings(t, finding.kinds),
            ),
            None => (None, vec![]),
        };
        out.push(FindingRecord {
            item_id: row.id,
            target_id,
            status: finding.status.as_str(),
            kinds: finding.kinds,
            inferred: finding.inferred,
            blocked_reason: blocked,
            warnings_json: serde_json::to_string(&warnings).unwrap_or_else(|_| "[]".into()),
            media_info_missing: finding.status == rules::Status::Unknown && finding.trace.media_info_missing,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::TargetDef;

    /// `n` items, each with the same file.
    fn bench_rows(n: i64) -> Vec<EvalRow> {
        let file = serde_json::to_string(&FileEvidence {
            audio: Some(crate::lang::parse_track_list("eng/fre")),
            embedded_subs: Some(crate::lang::parse_track_list("eng")),
            external_subs: Some(vec![]),
            ..FileEvidence::default()
        })
        .unwrap();
        (0..n)
            .map(|i| EvalRow {
                id: i,
                monitored: true,
                available: true,
                quality_profile_id: Some(1),
                original_lang: Some("eng".into()),
                tags_json: "[]".into(),
                series_type: None,
                file_json: Some(file.clone()),
            })
            .collect()
    }

    /// How long evaluating `rows` takes, checking the result.
    fn time_compute(rows: &[EvalRow]) -> std::time::Duration {
        let target: TargetDef = serde_json::from_value(serde_json::json!({
            "name": "t",
            "accept": [{ "audio": { "any_of": ["deu"] } },
                       { "audio": { "any_of": ["$original"] }, "subtitles": { "any_of": ["deu"] } }]
        }))
        .unwrap();
        let resolver = Resolver::single(1, target);
        let meta = Meta { languages: vec![], profiles: vec![], custom_formats: vec![], tags: vec![], media: None };
        let start = std::time::Instant::now();
        let out =
            compute(rows, &resolver, &Preflight::new(&meta), Policy { monitored_only: true, skip_unreleased: true });
        let elapsed = start.elapsed();
        assert_eq!(out.len(), rows.len());
        assert_eq!(out[0].status, "violation");
        elapsed
    }

    /// The SPEC §7.7 budget, 200 000 items in 500 ms, holds for an optimised build only:
    /// `cargo test --release`. A debug build is ~20x slower, and how much slower depends on the
    /// host (the CI runner is slow and shares its cores with the web job), so there the test checks
    /// what holds on any machine: the time grows linearly with the items. Linear is ~4x for 4x the
    /// items; a per-item cost that grows with the library (a quadratic slip) would be ~16x. Runs
    /// alternate between the sizes so load hits both alike, and the fastest of each counts, as load
    /// only ever adds time.
    #[test]
    fn evaluates_200k_items_within_budget() {
        if !cfg!(debug_assertions) {
            let rows = bench_rows(200_000);
            let fastest = (0..3).map(|_| time_compute(&rows)).min().unwrap();
            assert!(fastest < std::time::Duration::from_millis(500), "took {fastest:?} at best");
            return;
        }
        let (small, large) = (bench_rows(5_000), bench_rows(20_000));
        let (mut s, mut l) = (std::time::Duration::MAX, std::time::Duration::MAX);
        for _ in 0..3 {
            s = s.min(time_compute(&small));
            l = l.min(time_compute(&large));
        }
        eprintln!("evaluate: 5k items {s:?}, 20k items {l:?} (fastest of 3)");
        assert!(l < s * 8, "4x the items took {:.1}x the time ({s:?} → {l:?})", l.as_secs_f64() / s.as_secs_f64());
    }
}
