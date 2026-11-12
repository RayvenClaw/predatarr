//! Re-evaluate every item of an instance and store the findings (SPEC §4.2, §6.2).

use super::preflight::{NO_DUB, Preflight, dub_refused};
use super::sync::Meta;
use super::{Deps, Resolved, Resolver, SeriesType};
use crate::BoxError;
use crate::db::library::{self as db, EvalRow, FindingRecord};
use crate::db::outcomes::Cause;
use crate::db::waivers;
use crate::dub::{self, Knowledge, WHOLE_TITLE};
use crate::lang::Lang;
use crate::rules::{self, Facts, FileEvidence, Finding, Policy};
use crate::settings::{DubMode, InstanceSettings};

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
    // A file accepted as it was has changed since: it is judged as any other again.
    waivers::clear_stale(&deps.db, instance_id).await?;
    let rows = match scope {
        None => db::eval_rows(&deps.db, instance_id).await?,
        Some(ids) => db::eval_rows_for(&deps.db, ids).await?,
    };
    let now = crate::now();
    let dubs = Dubs::load(deps, &settings, instance_id, scope.map(|_| rows.as_slice()), now).await?;
    let kind = inst.kind.clone();
    // CPU-bound; 200 000 items must stay well under a second (SPEC §7.7).
    let findings = tokio::task::spawn_blocking(move || {
        compute(&rows, &resolver, &Preflight::new(&meta).for_kind(&kind), policy, &dubs)
    })
    .await?;
    let n = findings.len();
    match scope {
        None => db::write_findings(&deps.db, instance_id, &findings, now, cause).await?,
        Some(ids) => db::write_findings_for(&deps.db, instance_id, ids, &findings, now).await?,
    }
    if let Err(e) = crate::db::history::snapshot(&deps.db, instance_id, now).await {
        tracing::warn!(instance = instance_id, error = %e, "recording the history snapshot failed");
    }
    Ok(n)
}

/// What the evaluation knows of dubs, when the instance uses it (docs/specs/dub-availability.md).
#[derive(Default)]
pub struct Dubs {
    pub knowledge: Knowledge,
    pub rules: Option<dub::Rules>,
}

impl Dubs {
    /// The evidence on the titles of `rows`, or on all of the instance's without them.
    async fn load(
        deps: &Deps,
        settings: &InstanceSettings,
        instance_id: i64,
        rows: Option<&[EvalRow]>,
        now: i64,
    ) -> Result<Self, sqlx::Error> {
        if settings.dub_mode == DubMode::Off {
            return Ok(Self::default());
        }
        let titles: Option<Vec<i64>> = rows.map(|r| {
            let mut t: Vec<i64> = r.iter().map(|i| dub_scope(i).0).collect();
            t.sort_unstable();
            t.dedup();
            t
        });
        let knowledge = crate::db::dubs::knowledge(&deps.db, instance_id, titles.as_deref()).await?;
        Ok(Self { knowledge, rules: Some(dub::Rules::new(settings, now)) })
    }
}

/// The title and season an item's evidence is filed under.
fn dub_scope(row: &EvalRow) -> (i64, i64) {
    match row.kind.as_str() {
        "episode" => (row.series_arr_id.unwrap_or(row.arr_id), row.season.unwrap_or(WHOLE_TITLE)),
        _ => (row.arr_id, WHOLE_TITLE),
    }
}

pub fn compute(
    rows: &[EvalRow],
    resolver: &Resolver,
    preflight: &Preflight,
    policy: Policy,
    dubs: &Dubs,
) -> Vec<FindingRecord> {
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
        let facts = Facts {
            monitored: row.monitored,
            available: row.available,
            original,
            file: file.as_ref(),
            cutoff_score: preflight.cutoff_score(row.quality_profile_id),
        };
        let (target_id, mut finding, target) = match resolver.resolve(&tags, SeriesType::of(row.series_type.as_deref()))
        {
            Resolved::Target(id, def) => (Some(id), rules::evaluate(Some(def), &facts, policy), Some(def)),
            Resolved::Excluded => (None, rules::evaluate(None, &facts, policy), None),
            Resolved::Unassigned => (None, Finding::excluded("no_target"), None),
        };
        // What a person waived for the item, or for its current file (SPEC §4.4).
        let waived = match target {
            Some(_) => rules::waive(&mut finding, waivers::in_force(row, file.as_ref())),
            None => 0,
        };
        let (mut blocked, mut warnings) = match target {
            Some(t) => (
                preflight.blocked(&finding, row.quality_profile_id, t, original, file.as_ref()),
                preflight.warnings(t, finding.kinds, file.as_ref()),
            ),
            None => (None, vec![]),
        };
        // Only audio stands between this file and its target, and nobody released that audio.
        if let (Some(t), Some(dub_rules)) = (target, &dubs.rules)
            && finding.status == rules::Status::Violation
            && finding.kinds == rules::kinds::AUDIO
            && blocked.is_none()
            && dubs.knowledge.out_of_reach(t, original, file.as_ref(), dub_scope(row), dub_rules)
        {
            if dub_rules.mode == DubMode::On {
                blocked = Some(NO_DUB);
            } else {
                warnings.push(NO_DUB);
            }
        }
        // The wanted language is out there, but the item's own profile refuses every release of it
        // seen: searching again brings the same refusal (spec §4.1).
        if let (Some(t), Some(dub_rules), Some(profile)) = (target, &dubs.rules, row.quality_profile_id)
            && finding.status == rules::Status::Violation
            && finding.kinds == rules::kinds::AUDIO
            && blocked.is_none()
            && !warnings.contains(&NO_DUB)
            && let Some(reason) = dubs
                .knowledge
                .refused_by_profile(t, original, file.as_ref(), dub_scope(row), profile, dub_rules)
                .as_deref()
                .and_then(dub_refused)
        {
            if dub_rules.mode == DubMode::On {
                blocked = Some(reason);
            } else {
                warnings.push(reason);
            }
        }
        let media_info_missing = finding.status == rules::Status::Unknown && finding.trace.media_info_missing;
        // Without mediaInfo because the *arr never analyses files: say so, a rescan cannot help.
        if media_info_missing && preflight.media_info_off() {
            warnings.push(super::preflight::MEDIA_INFO_OFF);
        }
        out.push(FindingRecord {
            item_id: row.id,
            target_id,
            status: finding.status.as_str(),
            kinds: finding.kinds,
            inferred: finding.inferred,
            blocked_reason: blocked,
            warnings_json: serde_json::to_string(&warnings).unwrap_or_else(|_| "[]".into()),
            media_info_missing,
            subs_unclear: finding.trace.subtitles_unclear && finding.status != rules::Status::Ok,
            waived,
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
                kind: "movie".into(),
                arr_id: i,
                series_arr_id: None,
                season: None,
                monitored: true,
                available: true,
                quality_profile_id: Some(1),
                original_lang: Some("eng".into()),
                tags_json: "[]".into(),
                series_type: None,
                file_json: Some(file.clone()),
                waiver_kinds: 0,
                waiver_file_key: None,
                waiver_file_kinds: 0,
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
        let out = compute(
            rows,
            &resolver,
            &Preflight::new(&meta),
            Policy { monitored_only: true, skip_unreleased: true },
            &Dubs::default(),
        );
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
    /// only ever adds time. Rounds go on until the fastest times fit, up to ten: a release build
    /// beside the test (CI builds the image while the gates run) slowed all three 20k runs of the
    /// old fixed three rounds to 9.6x, while an idle host measures 4.0x in one round. No number of
    /// rounds gets a quadratic slip under 8x.
    #[test]
    fn evaluates_200k_items_within_budget() {
        if !cfg!(debug_assertions) {
            let rows = bench_rows(200_000);
            let fastest = (0..3).map(|_| time_compute(&rows)).min().unwrap();
            assert!(fastest < std::time::Duration::from_millis(500), "took {fastest:?} at best");
            return;
        }
        let (small, large) = (bench_rows(5_000), bench_rows(20_000));
        let (mut s, mut l) = (time_compute(&small), time_compute(&large));
        let mut rounds = 1;
        while rounds < 10 && l >= s * 8 {
            s = s.min(time_compute(&small));
            l = l.min(time_compute(&large));
            rounds += 1;
        }
        eprintln!("evaluate: 5k items {s:?}, 20k items {l:?} (fastest of {rounds})");
        assert!(l < s * 8, "4x the items took {:.1}x the time ({s:?} → {l:?})", l.as_secs_f64() / s.as_secs_f64());
    }
}
