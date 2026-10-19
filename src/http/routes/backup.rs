//! `/backup`: a secret-free configuration export, a restore for it, and a
//! database snapshot download.
//!
//! The configuration export holds targets, per-instance settings and tag
//! assignments, and the discovery settings and rules. It never holds an API key,
//! password hash or session, so it is safe to keep in a repository. Restore
//! applies it to instances that already exist (matched by name): predatarr can't
//! recreate an instance without its API key. The snapshot is the whole SQLite
//! database minus sessions and predatarr API keys; the *arr API keys in it stay
//! encrypted under the secret key file, which must be backed up separately.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path as FsPath;

use axum::Json;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::ConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use tokio::io::AsyncReadExt;
use utoipa::{IntoParams, ToSchema};

use crate::arr::ArrKind;
use crate::db::auth::audit;
use crate::db::discover as disc_db;
use crate::db::library::{self as db, AssignmentRow};
use crate::discover::rules::RuleDef;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::rules::TargetDef;
use crate::secrets::random_token;
use crate::settings::{InstanceSettings, SubtitleFix};

const FORMAT: &str = "predatarr-config";
const VERSION: u32 = 1;
const MAX_TARGETS: usize = 200;
const MAX_INSTANCES: usize = 50;
const MAX_OVERRIDES: usize = 100;
const TMP_DIR: &str = ".backup-tmp";
const CHUNK: usize = 64 * 1024;

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupTarget {
    pub definition: TargetDef,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupOverride {
    pub tag_id: i64,
    /// Target name; `null` excludes items with this tag.
    pub target: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupInstance {
    /// Restore matches an existing instance by this name (case-insensitive).
    pub name: String,
    pub kind: ArrKind,
    /// Informational. Restore never changes the URL or the API key.
    pub base_url: String,
    pub settings: InstanceSettings,
    /// Target name for items no override matches; `null` excludes them.
    pub default_target: Option<String>,
    pub overrides: Vec<BackupOverride>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupRule {
    pub position: i64,
    pub definition: RuleDef,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigBackup {
    /// Always `predatarr-config`.
    pub format: String,
    pub version: u32,
    pub exported_at: i64,
    pub targets: Vec<BackupTarget>,
    pub instances: Vec<BackupInstance>,
    /// The discovery settings object, if any were saved.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub discovery_settings: Option<serde_json::Value>,
    /// Exported for reference; restore leaves rules alone because they point at Sonarr instance ids.
    #[serde(default)]
    pub discovery_rules: Vec<BackupRule>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct RestoreQuery {
    /// Validate and report without changing anything.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Serialize, ToSchema)]
pub struct RestoreReport {
    pub dry_run: bool,
    pub targets_created: Vec<String>,
    pub targets_updated: Vec<String>,
    pub instances_restored: Vec<String>,
    /// Backed-up instances that don't exist here; add them (with their API key) and restore again.
    pub instances_skipped: Vec<String>,
    pub discovery_settings_restored: bool,
    /// Instances whose backup chose Bazarr for subtitles but that have no Bazarr connection here;
    /// they were restored with subtitle_fix = report. Connect Bazarr, then set it again.
    pub bazarr_not_connected: Vec<String>,
    /// Rules in the file that were not applied.
    pub discovery_rules_ignored: usize,
}

fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

/// The secret-free configuration of this predatarr.
#[utoipa::path(get, path = "/api/v1/backup/config", tag = "backup", responses((status = 200, body = ConfigBackup)))]
pub async fn export_config(State(st): State<AppState>, _: Principal) -> Result<Json<ConfigBackup>, ApiError> {
    let targets = db::list_targets(&st.db).await?;
    let names: HashMap<i64, String> = targets.iter().map(|t| (t.id, t.name.clone())).collect();
    let targets = targets
        .iter()
        .map(|t| {
            let definition = serde_json::from_str(&t.definition_json).map_err(ApiError::internal)?;
            Ok(BackupTarget { definition })
        })
        .collect::<Result<Vec<_>, ApiError>>()?;

    let mut instances = Vec::new();
    for row in db::list_instances(&st.db).await? {
        let rows = db::assignments(&st.db, row.id).await?;
        let name_of = |id: Option<i64>| id.and_then(|id| names.get(&id).cloned());
        instances.push(BackupInstance {
            kind: ArrKind::parse(&row.kind).ok_or(ApiError::INTERNAL)?,
            settings: InstanceSettings::from_db(&row.settings_json),
            default_target: rows.iter().find(|r| r.arr_tag_id.is_none()).and_then(|r| name_of(r.target_id)),
            overrides: rows
                .iter()
                .filter_map(|r| r.arr_tag_id.map(|tag_id| BackupOverride { tag_id, target: name_of(r.target_id) }))
                .collect(),
            name: row.name,
            base_url: row.base_url,
        });
    }

    let discovery_settings = match disc_db::get_settings(&st.db).await? {
        Some(raw) => Some(serde_json::from_str(&raw).map_err(ApiError::internal)?),
        None => None,
    };
    let discovery_rules = disc_db::list_rules(&st.db)
        .await?
        .into_iter()
        .filter_map(|r| {
            let definition = serde_json::from_str(&r.definition_json).ok()?;
            Some(BackupRule { position: r.position, definition })
        })
        .collect();

    Ok(Json(ConfigBackup {
        format: FORMAT.into(),
        version: VERSION,
        exported_at: crate::now(),
        targets,
        instances,
        discovery_settings,
        discovery_rules,
    }))
}

/// A fully validated restore, ready to apply.
struct Plan {
    targets: Vec<(String, String)>,
    instances: Vec<PlannedInstance>,
    skipped: Vec<String>,
    bazarr_missing: Vec<String>,
}

struct PlannedInstance {
    id: i64,
    name: String,
    settings_json: String,
    default_target: Option<String>,
    overrides: Vec<(i64, Option<String>)>,
}

fn plan(backup: ConfigBackup, existing: &[db::InstanceRow], with_bazarr: &HashSet<i64>) -> Result<Plan, ApiError> {
    if backup.format != FORMAT || backup.version != VERSION {
        return Err(ApiError::invalid("This is not a predatarr configuration backup this version can read."));
    }
    if backup.targets.len() > MAX_TARGETS || backup.instances.len() > MAX_INSTANCES {
        return Err(ApiError::invalid("The backup holds too many targets or instances."));
    }

    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    for t in backup.targets {
        let mut def = t.definition;
        def.validate().map_err(ApiError::invalid)?;
        if !name_ok(&def.name) || !seen.insert(def.name.to_lowercase()) {
            return Err(ApiError::invalid("Target names must be unique, 1–64 characters, without control characters."));
        }
        let json = serde_json::to_string(&def).map_err(ApiError::internal)?;
        targets.push((def.name, json));
    }

    let mut instances = Vec::new();
    let mut skipped = Vec::new();
    let mut bazarr_missing = Vec::new();
    let mut used = HashSet::new();
    for mut inst in backup.instances {
        inst.settings.validate().map_err(ApiError::invalid)?;
        if inst.overrides.len() > MAX_OVERRIDES {
            return Err(ApiError::invalid("At most 100 tag overrides are allowed."));
        }
        let mut tags = HashSet::new();
        for o in &inst.overrides {
            if o.tag_id <= 0 || !tags.insert(o.tag_id) {
                return Err(ApiError::invalid("Tag ids must be positive and listed once."));
            }
        }
        let referenced =
            inst.overrides.iter().filter_map(|o| o.target.as_deref()).chain(inst.default_target.as_deref());
        for name in referenced {
            if !seen.contains(&name.to_lowercase()) {
                return Err(ApiError::invalid("A referenced target is not part of the backup."));
            }
        }
        let wanted = inst.name.trim().to_lowercase();
        // Same name, same kind: a Radarr backup never lands on a Sonarr instance.
        let Some(row) =
            existing.iter().find(|r| r.name.to_lowercase() == wanted && ArrKind::parse(&r.kind) == Some(inst.kind))
        else {
            skipped.push(inst.name);
            continue;
        };
        if !used.insert(row.id) {
            return Err(ApiError::invalid("An instance is listed twice."));
        }
        // A restore never creates a connection, and Bazarr needs one.
        if inst.settings.subtitle_fix == SubtitleFix::Bazarr && !with_bazarr.contains(&row.id) {
            inst.settings.subtitle_fix = SubtitleFix::Report;
            bazarr_missing.push(row.name.clone());
        }
        instances.push(PlannedInstance {
            id: row.id,
            name: row.name.clone(),
            settings_json: serde_json::to_string(&inst.settings).map_err(ApiError::internal)?,
            default_target: inst.default_target,
            overrides: inst.overrides.into_iter().map(|o| (o.tag_id, o.target)).collect(),
        });
    }
    Ok(Plan { targets, instances, skipped, bazarr_missing })
}

/// Apply a configuration backup to this predatarr. Targets are matched by name and
/// replaced; instances are matched by name and kind and get the backed-up settings
/// and assignments. Nothing is deleted, and no URL or API key changes.
#[utoipa::path(
    post, path = "/api/v1/backup/config", tag = "backup", params(RestoreQuery), request_body = ConfigBackup,
    responses((status = 200, body = RestoreReport), (status = 400, body = ErrorBody)),
)]
pub async fn restore_config(
    State(st): State<AppState>,
    principal: Principal,
    Query(q): Query<RestoreQuery>,
    ApiJson(backup): ApiJson<ConfigBackup>,
) -> Result<Json<RestoreReport>, ApiError> {
    let settings = match &backup.discovery_settings {
        Some(patch) => Some(st.discover.settings().await?.patched(patch).map_err(ApiError::invalid)?),
        None => None,
    };
    let rules_ignored = backup.discovery_rules.len();
    let existing = db::list_instances(&st.db).await?;
    let with_bazarr: HashSet<i64> = crate::db::bazarr::instance_ids(&st.db).await?.into_iter().collect();
    let plan = plan(backup, &existing, &with_bazarr)?;

    let current: HashMap<String, i64> =
        db::list_targets(&st.db).await?.into_iter().map(|t| (t.name.to_lowercase(), t.id)).collect();
    let mut report = RestoreReport {
        dry_run: q.dry_run,
        targets_created: vec![],
        targets_updated: vec![],
        instances_restored: plan.instances.iter().map(|i| i.name.clone()).collect(),
        instances_skipped: plan.skipped.clone(),
        discovery_settings_restored: settings.is_some(),
        bazarr_not_connected: plan.bazarr_missing.clone(),
        discovery_rules_ignored: rules_ignored,
    };
    for (name, _) in &plan.targets {
        if current.contains_key(&name.to_lowercase()) {
            report.targets_updated.push(name.clone());
        } else {
            report.targets_created.push(name.clone());
        }
    }
    if q.dry_run {
        return Ok(Json(report));
    }

    let now = crate::now();
    let mut ids = current;
    for (name, json) in &plan.targets {
        match ids.get(&name.to_lowercase()) {
            Some(&id) => {
                if matches!(db::update_target(&st.db, id, name, json, now).await?, db::Update::NameTaken) {
                    return Err(ApiError::INTERNAL);
                }
            }
            None => {
                let id = db::insert_target(&st.db, name, json, now).await?.ok_or(ApiError::INTERNAL)?;
                ids.insert(name.to_lowercase(), id);
            }
        }
    }
    let id_of = |name: &Option<String>| name.as_ref().and_then(|n| ids.get(&n.to_lowercase()).copied());
    for inst in &plan.instances {
        let mut row = db::get_instance(&st.db, inst.id).await?.ok_or(ApiError::NOT_FOUND)?;
        row.settings_json = inst.settings_json.clone();
        db::update_instance(&st.db, &row, now).await?;
        let mut rows: Vec<AssignmentRow> = inst
            .overrides
            .iter()
            .map(|(tag, target)| AssignmentRow { arr_tag_id: Some(*tag), target_id: id_of(target) })
            .collect();
        rows.push(AssignmentRow { arr_tag_id: None, target_id: id_of(&inst.default_target) });
        db::set_assignments(&st.db, inst.id, &rows).await?;
    }
    if let Some(next) = &settings {
        disc_db::put_settings(&st.db, &serde_json::to_string(next).map_err(ApiError::internal)?).await?;
        st.discover.emit("settings", None);
        st.discover.trigger(crate::discover::Control::Wake);
    }
    audit(
        &st.db,
        now,
        &principal.actor(),
        "config_restored",
        None,
        json!({
            "targets": plan.targets.len(),
            "instances": report.instances_restored.len(),
            "discovery_settings": report.discovery_settings_restored,
        }),
    )
    .await?;
    // Changed targets alter the findings of every instance that uses them, not only restored ones.
    let mut affected: HashSet<i64> = plan.instances.iter().map(|i| i.id).collect();
    for (name, _) in &plan.targets {
        if let Some(&id) = ids.get(&name.to_lowercase()) {
            affected.extend(db::target_users(&st.db, id).await?);
        }
    }
    for inst in &plan.instances {
        st.hunt.send(inst.id, crate::hunt::Control::Reload);
    }
    for id in affected {
        st.hunt.evaluate(id).await.map_err(ApiError::internal)?;
    }
    Ok(Json(report))
}

/// One snapshot at a time: each is a full copy of the database on disk.
static SNAPSHOT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Copy the live database into `dest` and strip what must not leave the host:
/// sessions and predatarr API key hashes. The final `VACUUM` rewrites the file so the
/// deleted rows don't linger in free pages.
async fn snapshot_to(st: &AppState, dest: &FsPath) -> Result<(), ApiError> {
    let dest_str = dest.to_str().ok_or(ApiError::INTERNAL)?;
    sqlx::query("VACUUM INTO ?").bind(dest_str).execute(&st.db).await?;
    let mut conn = SqliteConnectOptions::new().filename(dest).connect().await?;
    sqlx::query("DELETE FROM session").execute(&mut conn).await?;
    sqlx::query("DELETE FROM api_key").execute(&mut conn).await?;
    sqlx::query("VACUUM").execute(&mut conn).await?;
    sqlx::Connection::close(conn).await?;
    Ok(())
}

/// Download a consistent snapshot of the SQLite database. It excludes sessions and
/// predatarr API keys; the *arr API keys in it are encrypted under the secret key file,
/// so a restore needs that file too.
#[utoipa::path(
    get, path = "/api/v1/backup/database", tag = "backup",
    responses((status = 200, content_type = "application/octet-stream", description = "A SQLite database file")),
)]
pub async fn download_database(State(st): State<AppState>, principal: Principal) -> Result<Response, ApiError> {
    let _one_at_a_time = SNAPSHOT.lock().await;
    let dir = st.cfg.data_dir.join(TMP_DIR);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(ApiError::internal)?;
    // Leftovers from a crash between creating a snapshot and unlinking it.
    for entry in std::fs::read_dir(&dir).map_err(ApiError::internal)?.flatten() {
        let _ = std::fs::remove_file(entry.path());
    }
    let path = dir.join(format!("{}.db", random_token()));
    let result = snapshot_to(&st, &path).await;
    let file = match result {
        Ok(()) => tokio::fs::File::open(&path).await.map_err(ApiError::internal),
        Err(e) => Err(e),
    };
    // Unlinked once open: the stream keeps the data, nothing is left on disk afterwards.
    let _ = tokio::fs::remove_file(&path).await;
    let file = file?;
    let size = file.metadata().await.map_err(ApiError::internal)?.len();

    audit(&st.db, crate::now(), &principal.actor(), "database_downloaded", None, json!({ "bytes": size })).await?;
    let stream = futures_util::stream::unfold(file, |mut file| async move {
        let mut buf = vec![0u8; CHUNK];
        match file.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<_, std::io::Error>(buf), file))
            }
            Err(e) => Some((Err(e), file)),
        }
    });
    let disposition = format!("attachment; filename=\"predatarr-{}.db\"", crate::now());
    Response::builder()
        .header(CONTENT_TYPE, "application/octet-stream")
        .header(CONTENT_DISPOSITION, disposition)
        .header("content-length", size)
        .body(Body::from_stream(stream))
        .map_err(ApiError::internal)
}
