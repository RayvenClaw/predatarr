//! `/health`, `/system/status` and the local CA a device installs to trust this server.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use serde::Serialize;
use utoipa::ToSchema;

use crate::config::{Config, TlsMode};
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};

#[derive(Serialize, ToSchema)]
pub struct Health {
    pub status: &'static str,
}

#[derive(Serialize, ToSchema)]
pub struct SystemStatus {
    pub version: &'static str,
    /// The commit the image was built from (12 characters), when the build said.
    pub commit: Option<&'static str>,
    pub uptime_seconds: u64,
    pub db_size_bytes: i64,
    /// The newest database migration applied.
    pub schema_version: i64,
    /// The data volume; `null` when the system does not say.
    pub disk: Option<crate::sysmon::Disk>,
    /// The last database check; `null` before the first.
    pub integrity: Option<crate::sysmon::Integrity>,
    /// A database check is running now.
    pub integrity_running: bool,
    /// Background jobs with their last and next run.
    pub jobs: Vec<JobOut>,
    /// Copies of the database kept from before schema changes, newest first.
    pub migration_snapshots: Vec<SnapshotOut>,
    /// How many problems `/system/problems` lists.
    pub problems: usize,
    /// The last starts of the server, this one first, each with how it ended: `stopped` by itself,
    /// `failed` with an error, with a `panic`, or `lost` (killed, out of memory, power loss). At most 10.
    pub runs: Vec<crate::runs::Run>,
}

/// Liveness. Public, so it reveals nothing, not even the version.
#[utoipa::path(get, path = "/api/v1/health", tag = "system", security(()), responses((status = 200, body = Health)))]
pub async fn health() -> Json<Health> {
    Json(Health { status: "ok" })
}

#[derive(Serialize, ToSchema)]
pub struct DeviceCertificate {
    /// SHA-256 of the local CA, to compare with what a device shows before trusting it. Null when
    /// this server has no local CA: its certificate comes from a file or a TLS proxy.
    pub sha256: Option<String>,
}

/// The local CA, when this server generated its own certificates.
async fn local_ca(cfg: &Config) -> Result<Option<Vec<u8>>, ApiError> {
    if !matches!(cfg.tls, TlsMode::Auto { .. }) {
        return Ok(None);
    }
    let dir = cfg.data_dir.join("tls");
    match tokio::task::spawn_blocking(move || crate::tls::ca_der(&dir)).await {
        Ok(Ok(der)) => Ok(Some(der)),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(Err(e)) => Err(ApiError::internal(e)),
        Err(e) => Err(ApiError::internal(e)),
    }
}

#[utoipa::path(get, path = "/api/v1/system/certificate", tag = "system", responses((status = 200, body = DeviceCertificate)))]
pub async fn certificate(State(st): State<AppState>, _: Principal) -> Result<Json<DeviceCertificate>, ApiError> {
    let sha256 = local_ca(&st.cfg).await?.map(|der| crate::tls::fingerprint(&der));
    Ok(Json(DeviceCertificate { sha256 }))
}

/// The local CA as a file a phone's certificate installer takes. Public by nature, but like the
/// rest of the API it answers only to someone signed in.
#[utoipa::path(
    get, path = "/api/v1/system/certificate/download", tag = "system",
    responses((status = 200, content_type = "application/x-x509-ca-cert", description = "The certificate, DER"), (status = 404, body = ErrorBody)),
)]
pub async fn certificate_download(
    State(st): State<AppState>,
    _: Principal,
) -> Result<([(axum::http::HeaderName, &'static str); 2], Vec<u8>), ApiError> {
    let der = local_ca(&st.cfg).await?.ok_or(ApiError::NOT_FOUND)?;
    Ok((
        [
            (CONTENT_TYPE, "application/x-x509-ca-cert"),
            (CONTENT_DISPOSITION, "attachment; filename=\"predatarr-ca.crt\""),
        ],
        der,
    ))
}

/// Runs the status lists.
const RUNS_SHOWN: usize = 10;

#[utoipa::path(get, path = "/api/v1/system/status", tag = "system", responses((status = 200, body = SystemStatus)))]
pub async fn status(State(st): State<AppState>, _: Principal) -> Result<Json<SystemStatus>, ApiError> {
    let db_size_bytes = crate::sysmon::db_bytes(&st.db).await?;
    let schema_version: Option<i64> =
        sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations WHERE success = 1").fetch_one(&st.db).await?;
    let dir = st.cfg.data_dir.clone();
    let snapshots =
        tokio::task::spawn_blocking(move || crate::db::snapshot::list(&dir)).await.map_err(ApiError::internal)?;
    let migration_snapshots =
        snapshots.unwrap_or_default().into_iter().map(|(name, bytes)| SnapshotOut { name, bytes }).collect();
    Ok(Json(SystemStatus {
        version: crate::version::VERSION,
        commit: crate::version::short_commit(),
        uptime_seconds: st.started.elapsed().as_secs(),
        db_size_bytes,
        schema_version: schema_version.unwrap_or(0),
        disk: crate::sysmon::disk(&st.cfg.data_dir, db_size_bytes),
        integrity: crate::sysmon::last_integrity(&st.db).await?,
        integrity_running: crate::sysmon::integrity_running(),
        jobs: jobs(&st).await?,
        migration_snapshots,
        problems: problem_list(&st).await?.len(),
        runs: crate::runs::recent(RUNS_SHOWN),
    }))
}

/// One report at a time: the table sizes read every page of the file.
static STORAGE_BUSY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What each kind of data takes, its limit and what happens at the limit (Settings → Database).
#[utoipa::path(get, path = "/api/v1/system/storage", tag = "system", responses((status = 200, body = crate::storage::Storage)))]
pub async fn storage(State(st): State<AppState>, _: Principal) -> Result<Json<crate::storage::Storage>, ApiError> {
    let _one = STORAGE_BUSY.lock().await;
    st.flush_indexers_for_read().await;
    Ok(Json(crate::storage::report(&st.db, &st.cfg.data_dir).await?))
}

// ---- readiness ----------------------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct Ready {
    pub status: &'static str,
}

/// How long a readiness answer is reused: a probe polling every second must not turn into a
/// query per call, and anyone may call this.
const READY_CACHE_SECS: i64 = 2;
static READY_CHECKED: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static READY_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Readiness: the database answers a query and every migration this build ships is applied. Public
/// like `/health` and just as terse; a load balancer or orchestrator uses it to hold traffic back.
#[utoipa::path(
    get, path = "/api/v1/ready", tag = "system", security(()),
    responses((status = 200, body = Ready), (status = 503, body = Ready)),
)]
pub async fn ready(State(st): State<AppState>) -> (StatusCode, Json<Ready>) {
    use std::sync::atomic::Ordering::Relaxed;
    let now = crate::now();
    let ok = if now - READY_CHECKED.load(Relaxed) < READY_CACHE_SECS && READY_OK.load(Relaxed) {
        true
    } else {
        let applied = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            sqlx::query_scalar::<_, Option<i64>>("SELECT MAX(version) FROM _sqlx_migrations WHERE success = 1")
                .fetch_one(&st.db),
        )
        .await;
        let ok = matches!(applied, Ok(Ok(Some(v))) if v >= crate::db::snapshot::build_version());
        READY_OK.store(ok, Relaxed);
        READY_CHECKED.store(now, Relaxed);
        ok
    };
    if ok {
        (StatusCode::OK, Json(Ready { status: "ready" }))
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, Json(Ready { status: "not_ready" }))
    }
}

// ---- jobs ---------------------------------------------------------------------------------------

#[derive(Serialize, ToSchema)]
pub struct JobOut {
    /// Stable id: `backup`, `retention`, `integrity`, `discovery`, `updates` (while that check is on), `sync:<instance id>`,
    /// `hunt:<instance id>` or `indexer-sync:<instance id>`.
    pub id: String,
    pub title: &'static str,
    /// The instance it belongs to.
    pub subject: Option<String>,
    pub last_run_at: Option<i64>,
    /// `null` when it has not run since the data was created.
    pub last_ok: Option<bool>,
    /// A fixed code, never an upstream error text.
    pub last_error: Option<String>,
    pub next_run_at: Option<i64>,
    pub running: bool,
    /// `POST /system/jobs/{id}/run` starts it now.
    pub can_run: bool,
}

fn job(id: impl Into<String>, title: &'static str, subject: Option<String>, can_run: bool) -> JobOut {
    JobOut {
        id: id.into(),
        title,
        subject,
        last_run_at: None,
        last_ok: None,
        last_error: None,
        next_run_at: None,
        running: false,
        can_run,
    }
}

type InstanceJobRow =
    (i64, String, bool, Option<String>, String, Option<i64>, Option<bool>, Option<String>, Option<i64>, Option<String>);

async fn jobs(st: &AppState) -> Result<Vec<JobOut>, ApiError> {
    let mut out = Vec::new();
    let rows: Vec<InstanceJobRow> = sqlx::query_as(
        "SELECT i.id, i.name, i.enabled, i.paused_reason, i.settings_json, c.last_full_sync_at, c.last_sync_ok,
                c.last_sync_error, c.last_cycle_at, c.last_cycle_error
         FROM instance i LEFT JOIN checkpoint c ON c.instance_id = i.id ORDER BY i.name, i.id",
    )
    .fetch_all(&st.db)
    .await?;
    for (id, name, enabled, paused, settings_json, sync_at, sync_ok, sync_err, cycle_at, cycle_err) in rows {
        let settings = crate::settings::InstanceSettings::from_db(&settings_json);
        let live = enabled && paused.is_none();
        let mut sync = job(format!("sync:{id}"), "Library sync", Some(name.clone()), live);
        sync.last_run_at = sync_at;
        sync.last_ok = sync_ok;
        sync.last_error = sync_err;
        sync.next_run_at =
            live.then(|| sync_at.map_or_else(crate::now, |t| t + i64::from(settings.full_sync_interval)));
        out.push(sync);
        let mut hunt = job(format!("hunt:{id}"), "Hunt cycle", Some(name), false);
        hunt.last_run_at = cycle_at;
        hunt.last_ok = cycle_at.map(|_| cycle_err.is_none());
        hunt.last_error = cycle_err;
        hunt.next_run_at = live.then(|| cycle_at.map_or_else(crate::now, |t| t + i64::from(settings.cycle_interval)));
        out.push(hunt);
    }

    let indexer_sync = crate::db::indexers::list_sync(&st.db).await?;
    let names: std::collections::HashMap<i64, String> =
        sqlx::query_as::<_, (i64, String)>("SELECT id, name FROM instance")
            .fetch_all(&st.db)
            .await?
            .into_iter()
            .collect();
    for r in indexer_sync.into_iter().filter(|r| r.level != "off") {
        let mut j =
            job(format!("indexer-sync:{}", r.instance_id), "Indexer sync", names.get(&r.instance_id).cloned(), true);
        j.last_run_at = r.last_run_at;
        let error = r
            .last_result_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(|_| "failed".to_owned()));
        j.last_ok = r.last_run_at.map(|_| error.is_none());
        j.last_error = error;
        j.next_run_at = Some(r.last_run_at.map_or_else(crate::now, |t| t + r.drift_check_hours * 3600));
        out.push(j);
    }

    let state = crate::backup::State::load(&st.db).await?;
    let mut backup = job("backup", "Database snapshot", None, true);
    backup.last_run_at = state.last_run_at;
    backup.last_ok = state.last_run_at.map(|_| state.last_error.is_none());
    backup.last_error = state.last_error.clone();
    backup.next_run_at = state.next_run(crate::now());
    backup.running = crate::backup::running();
    out.push(backup);

    let mut retention = job("retention", "Retention", None, true);
    if let Some(r) = crate::sysmon::last_run("retention") {
        retention.last_run_at = Some(r.at);
        retention.last_ok = Some(r.ok);
        retention.last_error = r.error.map(str::to_owned);
        retention.next_run_at = Some(r.at + 300);
    }
    out.push(retention);

    let settings = st.discover.settings().await?;
    let mut discovery = job("discovery", "Discovery", None, settings.discovery_enabled);
    if let Some(run) = crate::db::discover::last_run(&st.db).await? {
        discovery.last_run_at = Some(run.started_at);
        discovery.running = run.finished_at.is_none() && st.discover.is_running();
        discovery.last_ok = run.outcome.as_deref().map(|o| matches!(o, "ok" | "partial" | "truncated"));
        discovery.last_error = run.outcome.filter(|o| o == "failed");
    }
    discovery.next_run_at = st.discover.next_run_at(&settings).await?;
    out.push(discovery);

    let updates = crate::updates::State::load(&st.db).await?;
    if updates.enabled {
        let mut check = job("updates", "Check for new versions", None, true);
        check.last_run_at = updates.last_run_at;
        check.last_ok = updates.last_run_at.map(|_| updates.last_error.is_none());
        check.next_run_at = updates.next_run(crate::now());
        check.last_error = updates.last_error;
        check.running = st.updates.checking();
        out.push(check);
    }

    let last = crate::sysmon::last_integrity(&st.db).await?;
    let mut integrity = job("integrity", "Database check", None, true);
    integrity.last_run_at = last.as_ref().map(|i| i.ran_at);
    integrity.last_ok = last.as_ref().map(|i| i.ok);
    integrity.last_error = last.as_ref().filter(|i| !i.ok).map(|_| "damaged".to_owned());
    integrity.next_run_at = Some(crate::sysmon::next_integrity(last.as_ref(), crate::sysmon::started_at()));
    integrity.running = crate::sysmon::integrity_running();
    out.push(integrity);
    Ok(out)
}

#[derive(Serialize, ToSchema)]
pub struct SnapshotOut {
    pub name: String,
    pub bytes: u64,
}

/// `GET /system/problems`: everything wrong right now.
#[utoipa::path(get, path = "/api/v1/system/problems", tag = "system", responses((status = 200, body = Vec<crate::sysmon::Problem>)))]
pub async fn problems(State(st): State<AppState>, _: Principal) -> Result<Json<Vec<crate::sysmon::Problem>>, ApiError> {
    Ok(Json(problem_list(&st).await?))
}

pub(crate) async fn problem_list(st: &AppState) -> Result<Vec<crate::sysmon::Problem>, ApiError> {
    let providers = st.streams.provider_snapshots().await;
    Ok(crate::sysmon::problems(&st.db, &st.cfg.data_dir, providers).await?)
}

/// `POST /system/integrity`: check the database now. The check reads the whole file, so it runs
/// in the background; the result shows in the status.
#[utoipa::path(
    post, path = "/api/v1/system/integrity", tag = "system",
    responses((status = 202), (status = 409, body = ErrorBody)),
)]
pub async fn run_integrity(State(st): State<AppState>, principal: Principal) -> Result<StatusCode, ApiError> {
    start_integrity(&st, &principal).await
}

async fn start_integrity(st: &AppState, principal: &Principal) -> Result<StatusCode, ApiError> {
    if crate::sysmon::integrity_running() {
        return Err(ApiError::new(StatusCode::CONFLICT, "already_running", "A check is already running."));
    }
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "integrity_check_started",
        None,
        serde_json::json!({}),
    )
    .await?;
    let db = st.db.clone();
    tokio::spawn(async move {
        if let Err(e) = crate::sysmon::run_integrity(&db).await {
            tracing::warn!(error = %e, "the integrity check failed to store its result");
        }
    });
    Ok(StatusCode::ACCEPTED)
}

/// `POST /system/jobs/{id}/run`: start a job now. Only jobs that are safe to start by hand
/// (`can_run` in the list): they cannot lose data and a job already running is not started twice.
#[utoipa::path(
    post, path = "/api/v1/system/jobs/{id}/run", tag = "system", params(("id" = String, Path)),
    responses((status = 202), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)),
)]
pub async fn run_job(
    State(st): State<AppState>,
    principal: Principal,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if id.len() > 40 {
        return Err(ApiError::NOT_FOUND);
    }
    let instance = |prefix: &str| id.strip_prefix(prefix).and_then(|n| n.parse::<i64>().ok());
    match id.as_str() {
        "integrity" => return start_integrity(&st, &principal).await,
        "backup" => {
            let running = crate::backup::begin().ok_or(ApiError::new(
                StatusCode::CONFLICT,
                "already_running",
                "A snapshot is already being written.",
            ))?;
            let (db, dir) = (st.db.clone(), st.cfg.data_dir.clone());
            tokio::spawn(async move {
                let _ = crate::backup::run(&db, &dir, running).await;
            });
        }
        "retention" => {
            let db = st.db.clone();
            tokio::spawn(async move {
                let started = std::time::Instant::now();
                let r = match crate::retention::Retention::load(&db).await {
                    Ok(r) => crate::retention::apply(&db, &r, crate::now()).await.map(|_| ()),
                    Err(e) => Err(e),
                };
                crate::sysmon::record("retention", r.map_err(|_| "failed"), started);
            });
        }
        "discovery" => {
            if !st.discover.settings().await?.discovery_enabled {
                return Err(ApiError::new(StatusCode::CONFLICT, "disabled", "Discovery is off."));
            }
            st.discover.trigger(crate::discover::service::Control::Run);
        }
        "updates" => {
            if !crate::updates::State::load(&st.db).await?.enabled {
                return Err(ApiError::new(StatusCode::CONFLICT, "disabled", "The check for new versions is off."));
            }
            let updates = st.updates.clone();
            tokio::spawn(async move {
                if let Err(e) = updates.check().await {
                    tracing::warn!(error = %e, "the check for new versions could not use the database");
                }
            });
        }
        _ if instance("sync:").is_some() => {
            let n = instance("sync:").unwrap_or_default();
            let inst = crate::db::library::get_instance(&st.db, n).await?.ok_or(ApiError::NOT_FOUND)?;
            if !inst.enabled || inst.paused_reason.is_some() {
                return Err(ApiError::new(StatusCode::CONFLICT, "instance_paused", "The instance is off or paused."));
            }
            st.hunt.request_sync(n);
        }
        _ if instance("indexer-sync:").is_some() => {
            let n = instance("indexer-sync:").unwrap_or_default();
            let row = crate::db::indexers::get_sync(&st.db, n).await?.ok_or(ApiError::NOT_FOUND)?;
            if row.level == "off" {
                return Err(ApiError::new(StatusCode::CONFLICT, "disabled", "Indexer sync is off for this instance."));
            }
            let indexers = st.indexers.clone();
            tokio::spawn(async move {
                if let Err(e) = indexers.sync_apply(n, false).await {
                    tracing::warn!(instance = n, error = ?e, "a manual index sync did not run");
                }
            });
        }
        _ => return Err(ApiError::NOT_FOUND),
    }
    crate::db::auth::audit(&st.db, crate::now(), &principal.actor(), "job_run", Some(&id), serde_json::json!({}))
        .await?;
    Ok(StatusCode::ACCEPTED)
}
