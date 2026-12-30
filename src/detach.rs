//! Detach an instance (SPEC §7.15): take back, in one step, what predatarr wrote to the *arr: its
//! indexer entries, its webhook connection, its language formats and the profile changes it
//! recorded, its delay profile, and the extra-file settings it changed. Only what predatarr made
//! and recorded is touched; what a person changed since is left as it is. The instance stays in
//! predatarr, paused (`detached`) with language formats and delay profiles off, so nothing is
//! written again until a person resumes it.

use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;

use crate::arrcfg::{self, Run};
use crate::db::library::{self as lib, InstanceRow};
use crate::http::AppState;
use crate::indexers::syncer::SyncError;
use crate::settings::{ArrWriteMode, InstanceSettings};

/// One kind of thing predatarr writes to the *arr.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DetachPart {
    /// `indexers`, `webhook`, `formats`, `delay`, `propers` or `extra_files` (Radarr only).
    pub part: String,
    /// What is (or was) removed or put back, in fixed words with counts, entry or field names.
    pub items: Vec<String>,
    /// A fixed code when this part could not be read or taken back; the other parts still run.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DetachReport {
    pub instance_id: i64,
    /// False for a preview.
    pub applied: bool,
    /// Nothing predatarr wrote was found (parts that failed to read are not counted).
    pub nothing: bool,
    pub parts: Vec<DetachPart>,
}

fn part(name: &str, result: Result<Vec<String>, String>) -> DetachPart {
    match result {
        Ok(items) => DetachPart { part: name.to_owned(), items, error: None },
        Err(code) => DetachPart { part: name.to_owned(), items: vec![], error: Some(code) },
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

fn sync_code(e: &SyncError) -> String {
    match e {
        SyncError::Arr(code) => (*code).to_owned(),
        SyncError::NotFound => "not_found".to_owned(),
        _ => "internal".to_owned(),
    }
}

fn formats_items(plan: &arrcfg::formats::Plan) -> Vec<String> {
    let mut out = Vec::new();
    if !plan.delete.is_empty() {
        out.push(format!("{} deleted", count(plan.delete.len(), "language format", "language formats")));
    }
    if !plan.profiles.is_empty() {
        out.push(format!("{} put back", count(plan.profiles.len(), "quality profile", "quality profiles")));
    }
    out
}

fn delay_items(plan: &arrcfg::delay::Plan) -> Vec<String> {
    let mut out = Vec::new();
    if !plan.delete.is_empty() {
        out.push(format!("{} deleted", count(plan.delete.len(), "delay profile", "delay profiles")));
    }
    if !plan.default_edits.is_empty() {
        out.push("the default delay profile put back".to_owned());
    }
    out
}

/// What a detach would take back (`apply` false), or take it back.
pub async fn detach(st: &AppState, inst: &InstanceRow, apply: bool, actor: &str) -> DetachReport {
    let deps = st.hunt.deps();
    // Formats and delay profiles are written under the worker's lock, like a sync's own writes.
    let lock = st.hunt.lock_for(inst.id);
    let _guard = if apply { Some(lock.lock().await) } else { None };
    let mut parts = Vec::new();

    let indexers = st.indexers.detach(inst.id, apply).await.map_err(|e| sync_code(&e));
    parts.push(part(
        "indexers",
        indexers.map(|names| names.into_iter().map(|n| format!("indexer entry {n}")).collect()),
    ));

    let webhook = st.webhooks.detach(inst.id, apply, actor).await.map_err(|e| e.code().to_owned());
    let webhook =
        webhook.map(|n| if n == 0 { vec![] } else { vec![format!("{} deleted", count(n, "webhook", "webhooks"))] });
    parts.push(part("webhook", webhook));

    // The other apps never get any.
    if crate::arr::MainKind::parse(&inst.kind).is_some() {
        let run = if apply { Run::Remove } else { Run::RemovePreview };
        // A write answers with what it did; the plan it carries is what it took back.
        let formats = arrcfg::language_formats(deps, inst, run, actor).await.map(|r| formats_items(&r.plan));
        parts.push(part("formats", formats.map_err(|e| e.code().to_owned())));
        let delay = arrcfg::delay_profiles(deps, inst, run, actor).await.map(|r| delay_items(&r.plan));
        parts.push(part("delay", delay.map_err(|e| e.code().to_owned())));
    }

    let propers = match arrcfg::propers_recorded(deps, inst.id).await {
        Ok(true) if apply => arrcfg::propers_undo(deps, inst, actor)
            .await
            .map(|(_, left)| if left { vec![] } else { vec!["Propers and Repacks put back".to_owned()] }),
        Ok(true) => Ok(vec!["Propers and Repacks put back".to_owned()]),
        Ok(false) => Ok(vec![]),
        Err(e) => Err(e),
    };
    parts.push(part("propers", propers.map_err(|e| e.code().to_owned())));

    if inst.kind == "radarr" {
        let extra = match arrcfg::extra_files_recorded(deps, inst.id).await {
            Ok(fields) if apply && !fields.is_empty() => arrcfg::extra_files_undo(deps, inst, actor)
                .await
                .map(|(_, left)| fields.into_iter().filter(|f| !left.contains(f)).collect::<Vec<_>>()),
            other => other,
        };
        let extra =
            extra.map(|fields| fields.into_iter().map(|f| format!("extra-file setting {f} put back")).collect());
        parts.push(part("extra_files", extra.map_err(|e| e.code().to_owned())));
    }

    let nothing = parts.iter().all(|p| p.items.is_empty());
    if apply && let Err(e) = after(st, inst, actor, &parts).await {
        tracing::warn!(instance = inst.id, error = %e, "recording the detach failed");
    }
    DetachReport { instance_id: inst.id, applied: apply, nothing, parts }
}

/// Keep it from writing again: language formats and delay profiles off, the instance paused.
async fn after(st: &AppState, inst: &InstanceRow, actor: &str, parts: &[DetachPart]) -> Result<(), sqlx::Error> {
    let now = crate::now();
    if let Some(mut row) = lib::get_instance(&st.db, inst.id).await? {
        let mut settings = InstanceSettings::from_db(&row.settings_json);
        settings.formats_mode = ArrWriteMode::Off;
        settings.delay_mode = ArrWriteMode::Off;
        if let Ok(json) = serde_json::to_string(&settings) {
            row.settings_json = json;
        }
        row.paused_reason = Some("detached".to_owned());
        lib::update_instance(&st.db, &row, now).await?;
    }
    let failed: Vec<&str> = parts.iter().filter(|p| p.error.is_some()).map(|p| p.part.as_str()).collect();
    let target = format!("instance:{}", inst.id);
    crate::db::auth::audit(&st.db, now, actor, "instance_detached", Some(&target), json!({ "failed": failed })).await?;
    tracing::info!(instance = inst.id, failed = failed.len(), "instance detached from its *arr");
    st.hunt.send(inst.id, crate::hunt::Control::Reload);
    Ok(())
}
