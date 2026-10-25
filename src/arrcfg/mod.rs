//! Settings predatarr manages in the *arr itself (docs/specs/arr-settings.md). Each feature has a
//! pure planner; this module reads what the *arr has, runs the planner and writes the plan.

use std::collections::{BTreeSet, HashMap};

use reqwest::Method;
use serde_json::{Value, json};

use crate::arr::models::LanguageRef;
use crate::arr::{ArrClient, ArrError, ArrKind};
use crate::db::arrcfg as db;
use crate::db::library::{self as lib, InstanceRow};
use crate::hunt::{Deps, Resolved, Resolver};
use crate::settings::InstanceSettings;

pub mod formats;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The *arr could not be reached or read.
    Arr(&'static str),
    /// The *arr refused a write; its message, scrubbed.
    Rejected(String),
    /// The plan changed since it was shown; Apply writes only what the user saw.
    PlanChanged,
    Internal,
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Arr(c) => c,
            Self::Rejected(_) => "arr_rejected",
            Self::PlanChanged => "plan_changed",
            Self::Internal => "internal",
        }
    }
}

impl From<ArrError> for Error {
    fn from(e: ArrError) -> Self {
        tracing::warn!(error = %e, "an *arr settings write could not talk to the *arr");
        Self::Arr(e.code())
    }
}

impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "*arr settings storage failed");
        Self::Internal
    }
}

impl From<crate::hunt::sync::SyncError> for Error {
    fn from(e: crate::hunt::sync::SyncError) -> Self {
        tracing::warn!(error = %e, "*arr settings: no client for the instance");
        Self::Arr(e.code())
    }
}

/// The *arr's validation message for a refused write.
fn rejection(body: &[u8]) -> String {
    let msg = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.as_array()?.first()?.get("errorMessage")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "The *arr refused the change.".to_owned());
    crate::indexers::sync::scrub(&msg)
}

async fn write(client: &ArrClient, method: Method, path: &str, body: &Value) -> Result<Vec<u8>, Error> {
    match client.write(method, path, body).await? {
        (200..=299, bytes) => Ok(bytes),
        (_, bytes) => Err(Error::Rejected(rejection(&bytes))),
    }
}

/// What to do with the language formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run<'a> {
    Preview,
    /// Write the plan; with a hash, only if the plan still has it.
    Apply {
        expected: Option<&'a str>,
    },
    /// Delete predatarr's formats and put back what it changed.
    Remove,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub plan: formats::Plan,
    pub hash: String,
    pub applied: bool,
}

/// Items per (profile, language): which profiles' items want which languages.
async fn wanted(deps: &Deps, instance_id: i64) -> Result<Vec<formats::Wanted>, Error> {
    let resolver = Resolver::load(&deps.db, instance_id).await?;
    let mut counts: HashMap<(i64, crate::lang::Lang), i64> = HashMap::new();
    for (profile_id, tags_json, n) in db::profile_tag_counts(&deps.db, instance_id).await? {
        let tags: Vec<i64> = serde_json::from_str(&tags_json).unwrap_or_default();
        if let Resolved::Target(_, t) = resolver.resolve(&tags) {
            // `$original` is no language of its own (spec §12 D1).
            for lang in t.preferred_audio_langs(None) {
                *counts.entry((profile_id, lang)).or_default() += n;
            }
        }
    }
    let mut out: Vec<formats::Wanted> =
        counts.into_iter().map(|((profile_id, lang), items)| formats::Wanted { profile_id, lang, items }).collect();
    out.sort_by_key(|w| (w.profile_id, w.lang));
    Ok(out)
}

fn recorded(rows: Vec<db::ChangeRow>) -> Vec<formats::Recorded> {
    rows.into_iter()
        .filter_map(|r| {
            Some(formats::Recorded {
                profile_id: r.object.strip_prefix("profile:")?.parse().ok()?,
                field: r.field,
                before: serde_json::from_str(&r.before_json).ok()?,
                after: serde_json::from_str(&r.after_json).ok()?,
            })
        })
        .collect()
}

struct Read {
    languages: Vec<LanguageRef>,
    profiles: Vec<Value>,
    formats: Vec<Value>,
}

async fn read(client: &ArrClient) -> Result<Read, Error> {
    Ok(Read {
        languages: client.get("/api/v3/language", &[]).await?,
        profiles: client.get("/api/v3/qualityprofile", &[]).await?,
        formats: client.get("/api/v3/customformat", &[]).await?,
    })
}

fn options(s: &InstanceSettings) -> formats::Options {
    formats::Options {
        score: i64::from(s.formats_score),
        raise_cutoff: s.formats_raise_cutoff,
        allow_upgrades: s.formats_allow_upgrades,
        language_any: s.formats_profile_language_any,
    }
}

/// Preview, apply or remove the language formats of an instance. The caller holds the instance's
/// worker lock (sync and evaluation must not run meanwhile).
pub async fn language_formats(deps: &Deps, inst: &InstanceRow, run: Run<'_>, actor: &str) -> Result<Report, Error> {
    let result = language_formats_inner(deps, inst, run, actor).await;
    if let Err(e) = &result
        && run != Run::Preview
        && *e != Error::PlanChanged
    {
        let msg = match e {
            Error::Rejected(m) => m.clone(),
            other => other.code().to_owned(),
        };
        db::formats_failed(&deps.db, inst.id, &msg, crate::now()).await?;
    }
    result
}

async fn language_formats_inner(deps: &Deps, inst: &InstanceRow, run: Run<'_>, actor: &str) -> Result<Report, Error> {
    let kind = ArrKind::parse(&inst.kind).ok_or(Error::Internal)?;
    let settings = InstanceSettings::from_db(&inst.settings_json);
    let client = crate::hunt::sync::client_for(deps, inst)?;
    let wanted = wanted(deps, inst.id).await?;
    let recorded = recorded(db::changes(&deps.db, inst.id, formats::FEATURE).await?);
    let remove = run == Run::Remove;
    let mut r = read(&client).await?;
    let plan_of = |r: &Read| {
        formats::plan(&formats::Inputs {
            kind,
            languages: &r.languages,
            profiles: &r.profiles,
            formats: &r.formats,
            wanted: &wanted,
            options: options(&settings),
            recorded: &recorded,
            remove,
        })
    };
    let first = plan_of(&r);
    let hash = first.hash();
    match run {
        Run::Preview => return Ok(Report { plan: first, hash, applied: false }),
        Run::Apply { expected: Some(h) } if h != hash => return Err(Error::PlanChanged),
        _ => {}
    }
    if first.is_empty() {
        return Ok(Report { plan: first, hash, applied: true });
    }
    let now = crate::now();
    let target = format!("instance:{}", inst.id);
    let audit = |action: &'static str, detail: Value| {
        let target = target.clone();
        async move { crate::db::auth::audit(&deps.db, now, actor, action, Some(&target), detail).await }
    };
    for f in &first.create {
        let lang = r.languages.iter().find(|l| l.id == f.arr_language_id).ok_or(Error::Internal)?;
        let bytes = write(&client, Method::POST, "/api/v3/customformat", &formats::format_resource(lang)).await?;
        let id = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v.get("id")?.as_i64());
        audit("formats_format_created", json!({ "name": f.name, "arr_id": id })).await?;
    }
    // The new formats are in every profile now, at score 0: plan their scores.
    let plan = if first.create.is_empty() {
        first.clone()
    } else {
        r = read(&client).await?;
        plan_of(&r)
    };
    let own: BTreeSet<i64> = r
        .formats
        .iter()
        .filter(|f| formats::managed_language(f, &r.languages).is_some())
        .filter_map(|f| f.get("id").and_then(Value::as_i64))
        .collect();
    for edit in &plan.profiles {
        let base = r
            .profiles
            .iter()
            .find(|p| p.get("id").and_then(Value::as_i64) == Some(edit.profile_id))
            .ok_or(Error::Internal)?;
        let body = formats::edited(base, edit);
        if !formats::only_allowed_changes(base, &body, &own) {
            tracing::error!(
                instance = inst.id,
                profile = edit.profile_id,
                "a profile write would change more than allowed"
            );
            return Err(Error::Internal);
        }
        write(&client, Method::PUT, &format!("/api/v3/qualityprofile/{}", edit.profile_id), &body).await?;
        let object = format!("profile:{}", edit.profile_id);
        for f in &edit.fields {
            if f.restore {
                db::forget_change(&deps.db, inst.id, &object, &f.field).await?;
            } else {
                let (before, after) = (f.from.to_string(), f.to.to_string());
                db::record_change(&deps.db, inst.id, &object, &f.field, formats::FEATURE, &before, &after, now).await?;
            }
        }
        audit("formats_profile_changed", json!({ "profile": edit.name, "scores": edit.scores, "fields": edit.fields }))
            .await?;
    }
    for (id, name) in &plan.delete {
        client.delete_custom_format(*id).await?;
        audit("formats_format_deleted", json!({ "name": name, "arr_id": id })).await?;
    }
    for (profile_id, field) in &plan.forget {
        db::forget_change(&deps.db, inst.id, &format!("profile:{profile_id}"), field).await?;
    }
    // The cached profiles and formats feed the preflight and the release filter: read them again,
    // so findings that were blocked become hunt candidates now.
    let meta = crate::hunt::sync::fetch_meta(&client, crate::now()).await?;
    lib::put_cache(&deps.db, inst.id, &meta).await?;
    crate::filter::changed();
    crate::hunt::evaluate::instance(deps, inst.id).await.map_err(|e| {
        tracing::error!(instance = inst.id, error = %e, "evaluating after the format changes failed");
        Error::Internal
    })?;
    let result =
        json!({ "created": first.create.len(), "deleted": plan.delete.len(), "profiles": plan.profiles.len() });
    db::formats_applied(&deps.db, inst.id, &result.to_string(), crate::now()).await?;
    tracing::info!(instance = inst.id, %result, "language formats applied");
    Ok(Report { plan, hash, applied: true })
}
