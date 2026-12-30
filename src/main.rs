//! CLI: serve | healthcheck | user add|passwd|reset-2fa|remove-passkeys|delete|rename|list | restore <snapshot> | gen-key | gen-cert --out <dir> <host>... | openapi
#![forbid(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use predatarr::BoxError;
use predatarr::arr::HttpClient;
use predatarr::config::{self, Config, LogFormat, SecretSource, TlsMode};
use predatarr::db::{self, auth as db_auth};
use predatarr::http::{self, AppState};
use predatarr::secrets::{self, SecretKey};
use predatarr::users;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

/// The image ships the GUI here (SPEC §10).
const WEB_DIR: &str = "/web";
const MAX_PASSWORD_FILE: u64 = 1024;
/// How long open connections may finish after a stop signal.
const SHUTDOWN_DRAIN: Duration = Duration::from_secs(10);

const HELP: &str = "\
Language-aware hunting for Radarr and Sonarr

Usage: predatarr <COMMAND>

Commands:
  serve               Run the server.
  healthcheck         Exit 0 if the local server answers /api/v1/health (container HEALTHCHECK).
  user add <NAME>     Create a user. The password is read from stdin (no echo on a terminal).
  user passwd <NAME>  Set a user's password and revoke all their sessions.
  user reset-2fa <NAME>  Turn two-factor sign-in off for a user who lost their codes.
  user remove-passkeys <NAME>  Remove every passkey of a user (a lost or stolen device).
  user list         List users with their last sign-in and two-factor state.
  user rename <NAME> <NEW-NAME>  Rename a user.
  user delete <NAME>  Delete a user and their sessions (never the last admin).
  user role <NAME> <admin|viewer>  Let a user do everything, or only watch the NZB library.
  rekey               Move every sealed value from PREDATARR_SECRET_KEY_PREVIOUS(_FILE) to PREDATARR_SECRET_KEY(_FILE).
                      Stop predatarr first; a copy of the database is written beside it before anything changes.
  detach <INSTANCE> [--yes]
                      Show what predatarr wrote into that Radarr/Sonarr (name or id); with --yes, take it back
                      and pause the instance. For when the GUI is gone. Stop predatarr first.
  restore <SNAPSHOT>  Replace the database with a snapshot (a file from <data>/migration-snapshots or <data>/backups).
                      Stop predatarr first; the replaced database stays as predatarr.db.before-restore.
  gen-key             Print a new secret key (64 hex chars) for PREDATARR_SECRET_KEY (or a file for PREDATARR_SECRET_KEY_FILE).
  gen-cert --out <DIR> <HOST>...
                      Write a self-signed cert.pem and key.pem (key mode 0600) for PREDATARR_TLS_CERT_FILE/_KEY_FILE.
                      <DIR>: directory to write into; it must exist and must not already hold cert.pem or key.pem.
                      <HOST>: DNS names or IP addresses the certificate is valid for (1–16).
  openapi             Print the HTTP API's OpenAPI document (the web GUI's types come from it).

Options:
  -h, --help     Print help
  -V, --version  Print version
";
const USAGE: &str = "\
Usage: predatarr serve | healthcheck | gen-key | openapi
       predatarr user add|passwd|reset-2fa|remove-passkeys|delete <NAME>
       predatarr user list | rename <NAME> <NEW-NAME> | role <NAME> <admin|viewer>
       predatarr restore <SNAPSHOT>
       predatarr rekey
       predatarr detach <INSTANCE> [--yes]
       predatarr gen-cert --out <DIR> <HOST>...
Try `predatarr --help` for more information.";

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    Version,
    Serve,
    Healthcheck,
    User(UserCommand),
    GenKey,
    GenCert { out: PathBuf, hosts: Vec<String> },
    Openapi,
    Restore { snapshot: PathBuf },
    Rekey,
    Detach { instance: String, apply: bool },
}

#[derive(Debug, PartialEq)]
enum UserCommand {
    Add { name: String },
    Passwd { name: String },
    ResetTwoFactor { name: String },
    RemovePasskeys { name: String },
    Delete { name: String },
    Rename { name: String, new_name: String },
    List,
    Role { name: String, role: &'static str },
}

/// Parse the arguments after the program name. `Err` is a usage error for stderr (exit 2).
/// Arguments are quoted with `{:?}` in errors so control characters and non-UTF-8 bytes show escaped.
fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, String> {
    let args: Vec<OsString> = args.into_iter().collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(Command::Help);
    }
    let mut args = args.into_iter();
    let first = args.next().ok_or("a command is required")?;
    let command = match first.to_str() {
        Some("help") => Command::Help,
        Some("-V" | "--version") => Command::Version,
        Some("serve") => Command::Serve,
        Some("healthcheck") => Command::Healthcheck,
        Some("gen-key") => Command::GenKey,
        Some("openapi") => Command::Openapi,
        Some("rekey") => Command::Rekey,
        Some("detach") => {
            let instance = positional(args.next(), "<INSTANCE>")?;
            let apply = match args.next() {
                None => false,
                Some(flag) if flag == "--yes" => true,
                Some(extra) => return Err(format!("unexpected argument {extra:?}")),
            };
            Command::Detach { instance, apply }
        }
        Some("restore") => {
            let snapshot = args
                .next()
                .filter(|a| !a.is_empty() && !a.as_bytes().starts_with(b"-"))
                .ok_or("restore needs a <SNAPSHOT> file")?;
            Command::Restore { snapshot: PathBuf::from(snapshot) }
        }
        Some("user") => {
            let action = args.next().ok_or(
                "`user` needs `add`, `passwd`, `rename`, `role`, `delete`, `list`, `reset-2fa` or `remove-passkeys`",
            )?;
            Command::User(match action.to_str() {
                Some("list") => UserCommand::List,
                Some("rename") => {
                    let name = positional(args.next(), "<NAME>")?;
                    UserCommand::Rename { name, new_name: positional(args.next(), "<NEW-NAME>")? }
                }
                Some("role") => {
                    let name = positional(args.next(), "<NAME>")?;
                    let role = match positional(args.next(), "<admin|viewer>")?.as_str() {
                        "admin" => "admin",
                        "viewer" => "viewer",
                        other => return Err(format!("unrecognized role {other:?}")),
                    };
                    UserCommand::Role { name, role }
                }
                Some(verb @ ("add" | "passwd" | "reset-2fa" | "remove-passkeys" | "delete")) => {
                    let name = positional(args.next(), "<NAME>")?;
                    match verb {
                        "add" => UserCommand::Add { name },
                        "passwd" => UserCommand::Passwd { name },
                        "delete" => UserCommand::Delete { name },
                        "remove-passkeys" => UserCommand::RemovePasskeys { name },
                        _ => UserCommand::ResetTwoFactor { name },
                    }
                }
                _ => return Err(format!("unrecognized user command {action:?}")),
            })
        }
        Some("gen-cert") => {
            let mut out = None;
            let mut hosts = Vec::new();
            while let Some(arg) = args.next() {
                let dir = if arg == "--out" {
                    args.next().filter(|d| !d.as_bytes().starts_with(b"-"))
                } else if let Some(dir) = arg.as_bytes().strip_prefix(b"--out=") {
                    Some(OsStr::from_bytes(dir).to_owned())
                } else {
                    hosts.push(positional(Some(arg), "<HOST>")?);
                    continue;
                };
                let dir = dir.filter(|d| !d.is_empty()).ok_or("--out needs a <DIR>")?;
                if out.replace(PathBuf::from(dir)).is_some() {
                    return Err("--out given more than once".into());
                }
            }
            let out = out.ok_or("gen-cert needs --out <DIR>")?;
            if hosts.is_empty() {
                return Err("gen-cert needs at least one <HOST>".into());
            }
            Command::GenCert { out, hosts }
        }
        _ => return Err(format!("unrecognized command {first:?}")),
    };
    match args.next() {
        None => Ok(command),
        Some(extra) => Err(format!("unexpected argument {extra:?}")),
    }
}

/// A required positional value: present, not a flag, and UTF-8.
fn positional(arg: Option<OsString>, what: &str) -> Result<String, String> {
    let arg = arg.ok_or_else(|| format!("missing {what}"))?;
    if arg.as_bytes().starts_with(b"-") {
        return Err(format!("unexpected argument {arg:?}"));
    }
    arg.into_string().map_err(|arg| format!("{what} {arg:?} is not valid UTF-8"))
}

fn main() -> ExitCode {
    let command = match parse(std::env::args_os().skip(1)) {
        Ok(command) => command,
        Err(e) => {
            eprintln!("predatarr: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Help => {
            print!("{HELP}");
            Ok(())
        }
        Command::Version => {
            println!("predatarr {}", predatarr::version::VERSION);
            Ok(())
        }
        Command::GenKey => {
            println!("{}", secrets::generate_key_hex());
            Ok(())
        }
        Command::GenCert { out, hosts } => gen_cert(&out, &hosts),
        Command::Openapi => {
            match predatarr::http::openapi().to_pretty_json() {
                Ok(json) => println!("{json}"),
                Err(e) => eprintln!("predatarr: {e}"),
            }
            Ok(())
        }
        Command::Healthcheck => healthcheck(),
        Command::Rekey => runtime().and_then(|rt| rt.block_on(rekey())),
        Command::Detach { instance, apply } => runtime().and_then(|rt| rt.block_on(detach(&instance, apply))),
        Command::Restore { snapshot } => runtime().and_then(|rt| rt.block_on(restore(&snapshot))),
        Command::User(command) => runtime().and_then(|rt| rt.block_on(user_command(command))),
        Command::Serve => {
            runtime().and_then(|rt| rt.block_on(serve())).inspect_err(|e| predatarr::runs::fail(&chain(e)))
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("predatarr: {}", chain(&e));
            ExitCode::FAILURE
        }
    }
}

type Result<T, E = BoxError> = std::result::Result<T, E>;

/// The error and its causes, outermost first: `PREDATARR_SECRET_KEY_FILE: the key file must …`.
fn chain(e: &BoxError) -> String {
    let mut line = e.to_string();
    for cause in std::iter::successors(e.source(), |c| c.source()) {
        line.push_str(&format!(": {cause}"));
    }
    line
}

/// Put a message in front of an error, or turn a `None` into one.
trait Context<T> {
    fn context(self, msg: impl Into<String>) -> Result<T>;
}

impl<T, E: Into<BoxError>> Context<T> for Result<T, E> {
    fn context(self, msg: impl Into<String>) -> Result<T> {
        self.map_err(|e| Box::new(Wrapped { msg: msg.into(), source: e.into() }) as BoxError)
    }
}

impl<T> Context<T> for Option<T> {
    fn context(self, msg: impl Into<String>) -> Result<T> {
        self.ok_or_else(|| msg.into().into())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{msg}")]
struct Wrapped {
    msg: String,
    source: BoxError,
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread().enable_all().build()?)
}

fn init_tracing(cfg: &Config) {
    use predatarr::logger::{Filter, Format, Logger, Output};

    let parsed = Filter::parse(&cfg.log_filter);
    let unreadable = parsed.is_none();
    let filter = parsed.or_else(|| Filter::parse("info")).expect("a plain level is a filter");
    let format = match cfg.log_format {
        LogFormat::Json => Format::Json,
        LogFormat::Pretty => Format::Pretty,
    };
    Logger::new(filter, Some(Output::stderr(format))).init().expect("nothing set a logger before this");
    if unreadable {
        tracing::warn!("PREDATARR_LOG cannot be read; logging at info");
    }
}

fn gen_cert(out: &Path, hosts: &[String]) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let (cert, key) = predatarr::tls::generate(hosts)?;
    let write = |name: &str, mode: u32, contents: &str| -> Result<()> {
        let path = out.join(name);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&path)
            .context(format!("creating {}", path.display()))?;
        file.write_all(contents.as_bytes())?;
        Ok(())
    };
    write("key.pem", 0o600, &key)?;
    write("cert.pem", 0o644, &cert)?;
    eprintln!("Wrote {0}/cert.pem and {0}/key.pem.", out.display());
    Ok(())
}

async fn serve() -> Result<()> {
    let cfg = Config::from_env()?;
    init_tracing(&cfg);
    predatarr::panics::install();
    cfg.check_data_dir()?;
    let key = load_key(&cfg.secret_key, "PREDATARR_SECRET_KEY")?;
    let key = match &cfg.previous_secret_key {
        Some(previous) => key.with_previous(load_key(previous, "PREDATARR_SECRET_KEY_PREVIOUS")?),
        None => key,
    };
    let lock = db::snapshot::DataLock::try_take(&cfg.data_dir)
        .context("locking the data directory")?
        .context("another predatarr is already using this data directory (PREDATARR_DATA_DIR)")?;
    predatarr::runs::begin(&cfg.data_dir);
    let pool = db::open_keeping(&cfg.data_dir, cfg.migration_snapshots).await.context("opening the database")?;
    bootstrap_admin(&cfg, &pool).await?;

    let extra_ca = match &cfg.extra_ca_file {
        Some(path) => Some(read_small_file(path, 4 * 1024 * 1024).context("PREDATARR_EXTRA_CA_FILE")?),
        None => None,
    };
    let http_client = HttpClient::new(extra_ca.as_deref())?;

    let bind = cfg.bind;
    let tls = match &cfg.tls {
        TlsMode::Off => None,
        TlsMode::Files(files) => Some((files.cert.clone(), files.key.clone())),
        TlsMode::Auto { hosts } => {
            let dir = cfg.data_dir.join("tls");
            let paths = predatarr::tls::ensure_generated(&dir, hosts)
                .context(format!("generating certificates in {}", dir.display()))?;
            let ca = predatarr::tls::ca_der(&dir).context("reading the local CA")?;
            let ca_sha256 = predatarr::tls::fingerprint(&ca);
            tracing::info!(dir = %dir.display(), ca_sha256, "serving https with a certificate from predatarr's local CA; set PREDATARR_TLS_CERT_FILE/_KEY_FILE for your own, or PREDATARR_TLS=off behind a TLS proxy");
            Some(paths)
        }
    };
    predatarr::proxy::adopt_legacy(&pool, &key, predatarr::now()).await.context("moving indexer proxies")?;
    predatarr::proxy::link_backups(&pool, &key, None).await.context("reading the backups of VPNs")?;
    let state = tokio::task::spawn_blocking(move || AppState::new(pool, cfg, key, http_client)).await?;
    tokio::spawn(purge_sessions(state.db.clone()));
    state.hunt.start_all().await.context("starting instance workers")?;
    state.discover.start();
    state.indexers.start_janitor();
    predatarr::retention::start(state.db.clone());
    predatarr::http::routes::nzb_check::spawn_checker(state.clone());
    predatarr::http::routes::nzb_offline::spawn_worker(state.clone());
    state.search_images.start(state.db.clone(), std::sync::Arc::clone(&state.key));
    predatarr::sysmon::start(state.db.clone(), state.cfg.data_dir.clone());
    predatarr::accounts::start(state.db.clone());
    predatarr::backup::start(state.db.clone(), state.cfg.data_dir.clone());
    predatarr::notify::start(predatarr::http::routes::notify::sender(&state));
    predatarr::mediaserver::start(predatarr::http::routes::media_servers::sender(&state));
    // Which release ran since when, for the marks of the compliance trend.
    if let Err(e) = predatarr::db::history::note_version(
        &state.db,
        predatarr::version::VERSION,
        predatarr::version::COMMIT,
        predatarr::now(),
    )
    .await
    {
        tracing::warn!(error = %e, "could not record the running version");
    }
    state.updates.start();
    predatarr::db::start_maintenance(state.db.clone());
    predatarr::logs::start_store(state.db.clone());
    predatarr::runs::report();
    predatarr::runs::start_heartbeat();
    state.titles.start();
    state.filter.start();
    state.dubs.start(state.hunt.clone());
    predatarr::http::dub_checks::start(state.clone());
    state.indexers.start_sync_loop();
    state.webhooks.start_loop();
    state.images.start(state.hunt.events.subscribe());
    let plain = state.cfg.plain_http.enabled;
    let plain_nets = state.cfg.plain_http.nets.clone();
    let plain_conns = state.plain_conns.clone();
    let web_dir = Path::new(WEB_DIR);
    let st = state.clone();
    let last = state.clone();
    let app = http::router(state, web_dir.is_dir().then_some(web_dir));

    let stop = async move {
        shutdown_signal().await;
        st.shutdown();
    };
    let limits = predatarr::listener::Limits::new(SHUTDOWN_DRAIN);
    let listener = tokio::net::TcpListener::bind(bind).await.context(format!("binding {bind}"))?;
    if let Some((cert, key)) = tls {
        predatarr::tls::install_provider();
        let config = predatarr::tls::load(&cert, &key)
            .await
            .context("PREDATARR_TLS_CERT_FILE / PREDATARR_TLS_KEY_FILE: cannot load a PEM certificate chain and key")?;
        let plain = plain.then_some((plain_nets, plain_conns));
        tracing::info!(%bind, version = predatarr::version::VERSION, commit = predatarr::version::COMMIT.unwrap_or("-"), tls = true, plain_http = plain.is_some(), "listening");
        let acceptor = predatarr::listener::SniffAcceptor::new(config, plain);
        predatarr::tls::watch(acceptor.handle(), cert, key, predatarr::tls::WATCH_EVERY);
        predatarr::listener::serve(listener, Some(acceptor), app, limits, stop).await;
    } else {
        tracing::info!(%bind, version = predatarr::version::VERSION, commit = predatarr::version::COMMIT.unwrap_or("-"), tls = false, "listening");
        predatarr::listener::serve(listener, None, app, limits, stop).await;
    }
    tracing::info!("server stopped; writing out pending counters");
    last.finish().await;
    predatarr::runs::finish();
    drop(lock);
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("installing the SIGTERM handler");
    tokio::select! {
        _ = ctrl_c => {},
        _ = term.recv() => {},
    }
    tracing::info!("shutting down");
}

async fn purge_sessions(pool: sqlx::SqlitePool) {
    let mut tick = tokio::time::interval(Duration::from_secs(3600));
    loop {
        tick.tick().await;
        let now = predatarr::now();
        if let Err(e) = db_auth::purge_sessions(&pool, now, http::auth::SESSION_IDLE_SECS).await {
            tracing::warn!(error = %e, "purging expired sessions failed");
        }
        if let Err(e) = db_auth::purge_two_factor(&pool, now, now - http::routes::two_factor::SETUP_SECS).await {
            tracing::warn!(error = %e, "purging two-factor challenges failed");
        }
        if let Err(e) = predatarr::db::passkeys::purge_challenges(&pool, now).await {
            tracing::warn!(error = %e, "purging used passkey challenges failed");
        }
    }
}

/// Create the first user from PREDATARR_ADMIN_PASSWORD(_FILE), only while none exists.
async fn bootstrap_admin(cfg: &Config, pool: &sqlx::SqlitePool) -> Result<()> {
    if db_auth::count_users(pool).await? > 0 {
        return Ok(());
    }
    let Some(source) = &cfg.admin_password else {
        tracing::warn!(
            "no user exists; create one with `predatarr user add <name>` or PREDATARR_ADMIN_PASSWORD(_FILE)"
        );
        return Ok(());
    };
    let password = match source {
        SecretSource::File(path) => read_password_file(path).context("PREDATARR_ADMIN_PASSWORD_FILE")?,
        SecretSource::Inline(value) => Zeroizing::new(value.expose().to_owned()),
    };
    create_user(pool, &cfg.admin_user, password, "bootstrap").await?;
    tracing::info!(username = %cfg.admin_user, "created the admin user from the configured admin password");
    Ok(())
}

fn read_password_file(path: &Path) -> Result<Zeroizing<String>> {
    let file = std::fs::File::open(path).context("cannot be read")?;
    let mut raw = Zeroizing::new(String::new());
    file.take(MAX_PASSWORD_FILE + 1).read_to_string(&mut raw).context("cannot be read")?;
    if raw.len() as u64 > MAX_PASSWORD_FILE {
        return Err("is too large".into());
    }
    Ok(Zeroizing::new(raw.trim_end_matches(['\n', '\r']).to_owned()))
}

async fn create_user(pool: &sqlx::SqlitePool, name: &str, password: Zeroizing<String>, actor: &str) -> Result<()> {
    users::validate_username(name)?;
    users::validate_password(&password)?;
    let hash = tokio::task::spawn_blocking(move || users::hash_password(&password)).await?;
    let now = predatarr::now();
    if db_auth::insert_user(pool, name, &hash, now).await?.is_none() {
        if db_auth::count_users(pool).await? >= db_auth::MAX_USERS {
            return Err(format!("at most {} users can exist: delete one first", db_auth::MAX_USERS).into());
        }
        return Err(format!("user `{name}` already exists").into());
    }
    db_auth::audit(pool, now, actor, "user_created", Some(&format!("user:{name}")), json!({})).await?;
    Ok(())
}

fn load_key(source: &SecretSource, var: &str) -> Result<SecretKey> {
    match source {
        SecretSource::File(path) => SecretKey::load(path).context(format!("{var}_FILE")),
        SecretSource::Inline(value) => SecretKey::from_hex(value.expose()).context(var.to_owned()),
    }
}

/// `predatarr rekey`: seal everything again under the new key, in one transaction.
async fn rekey() -> Result<()> {
    let cfg = Config::from_env()?;
    cfg.check_data_dir()?;
    let previous = cfg
        .previous_secret_key
        .as_ref()
        .context("PREDATARR_SECRET_KEY_PREVIOUS (or _FILE) must hold the key the data is sealed under now")?;
    let (old, new) =
        (load_key(previous, "PREDATARR_SECRET_KEY_PREVIOUS")?, load_key(&cfg.secret_key, "PREDATARR_SECRET_KEY")?);
    let _lock = db::snapshot::DataLock::try_take(&cfg.data_dir)
        .context("locking the data directory")?
        .context("predatarr is running on this data directory; stop it before rekeying")?;
    let pool = db::open_keeping(&cfg.data_dir, cfg.migration_snapshots).await.context("opening the database")?;
    // The copy holds every secret under the OLD key: delete it once the new key is verified.
    let copy = db::snapshot::copy_now(&cfg.data_dir).await.context("writing the copy before rekeying")?;
    eprintln!(
        "Wrote {} before changing anything (it still holds the old key's secrets: delete it when you are done).",
        copy.display()
    );
    let report = predatarr::rekey::rekey(&pool, &old, &new).await.context("rekeying")?;
    db_auth::audit(&pool, predatarr::now(), "cli", "secret_key_rotated", None, json!({ "resealed": report.resealed }))
        .await?;
    eprintln!(
        "Sealed {} value(s) under the new key ({} already were). Deleted {} cache row(s), {} recovery code(s) and {} watch position(s), which cannot move.",
        report.resealed, report.already, report.cache_rows, report.recovery_codes, report.positions
    );
    eprintln!("Now remove PREDATARR_SECRET_KEY_PREVIOUS(_FILE) and start predatarr.");
    pool.close().await;
    Ok(())
}

/// `predatarr detach <instance> [--yes]`: what predatarr wrote into the *arr, and with `--yes` take it
/// back (SPEC §7.15), without the server and its GUI.
async fn detach(instance: &str, apply: bool) -> Result<()> {
    let cfg = Config::from_env()?;
    cfg.check_data_dir()?;
    let key = load_key(&cfg.secret_key, "PREDATARR_SECRET_KEY")?;
    let key = match &cfg.previous_secret_key {
        Some(previous) => key.with_previous(load_key(previous, "PREDATARR_SECRET_KEY_PREVIOUS")?),
        None => key,
    };
    let _lock = db::snapshot::DataLock::try_take(&cfg.data_dir)
        .context("locking the data directory")?
        .context("predatarr is running on this data directory; stop it first, or use Detach in the GUI")?;
    let extra_ca = match &cfg.extra_ca_file {
        Some(path) => Some(read_small_file(path, 4 * 1024 * 1024).context("PREDATARR_EXTRA_CA_FILE")?),
        None => None,
    };
    let http_client = HttpClient::new(extra_ca.as_deref())?;
    let pool = db::open_keeping(&cfg.data_dir, cfg.migration_snapshots).await.context("opening the database")?;
    let instances = db::library::list_instances(&pool).await?;
    let inst = instances
        .into_iter()
        .find(|i| i.name == instance || i.id.to_string() == instance)
        .context(format!("no instance is named {instance:?}"))?;
    let state = AppState::new(pool.clone(), cfg, key, http_client);
    let report = predatarr::detach::detach(&state, &inst, apply, "cli").await;
    for p in &report.parts {
        match &p.error {
            Some(code) => eprintln!("{}: could not be {} ({code})", p.part, if apply { "taken back" } else { "read" }),
            None if p.items.is_empty() => eprintln!("{}: nothing of predatarr's", p.part),
            None => p.items.iter().for_each(|i| eprintln!("{}: {i}", p.part)),
        }
    }
    if !apply {
        eprintln!("Nothing changed. Run again with --yes to take this back and pause the instance.");
    } else {
        eprintln!("Done; {} is paused (detached). Resume it in the GUI to use it again, or delete it.", inst.name);
    }
    pool.close().await;
    if report.parts.iter().any(|p| p.error.is_some()) {
        return Err("some parts could not be done; see above".into());
    }
    Ok(())
}

/// `predatarr restore <snapshot>`: nothing but files; the database is not opened for writing.
async fn restore(snapshot: &Path) -> Result<()> {
    let data_dir = config::data_dir_from_env()?;
    let done = db::snapshot::restore(&data_dir, snapshot).await?;
    eprintln!("Restored the snapshot (schema version {}, {} bytes).", done.version, done.bytes);
    match done.kept {
        Some(kept) => eprintln!("The replaced database is kept as {}.", kept.display()),
        None => eprintln!("There was no database to replace."),
    }
    if done.version < db::snapshot::build_version() {
        eprintln!("It is from an older schema; predatarr migrates it at the next start (and writes a snapshot first).");
    }
    Ok(())
}

async fn user_command(command: UserCommand) -> Result<()> {
    let data_dir = config::data_dir_from_env()?;
    config::check_data_dir(&data_dir)?;
    let pool =
        db::open_keeping(&data_dir, config::migration_snapshots_from_env()?).await.context("opening the database")?;
    match command {
        UserCommand::Add { name } => {
            users::validate_username(&name)?;
            let password = read_new_password()?;
            create_user(&pool, &name, password, "cli").await?;
            eprintln!("Created user `{name}`.");
        }
        UserCommand::Passwd { name } => {
            let user = db_auth::find_user(&pool, &name).await?.context(format!("no user `{name}`"))?;
            let password = read_new_password()?;
            users::validate_password(&password)?;
            let hash = tokio::task::spawn_blocking(move || users::hash_password(&password)).await?;
            db_auth::set_password(&pool, user.id, &hash).await?;
            let revoked = db_auth::delete_user_sessions(&pool, user.id, None).await?;
            db_auth::audit(
                &pool,
                predatarr::now(),
                "cli",
                "password_changed",
                Some(&format!("user:{}", user.username)),
                json!({ "revoked_sessions": revoked }),
            )
            .await?;
            eprintln!("Password changed for `{}`; {revoked} session(s) revoked.", user.username);
        }
        UserCommand::Role { name, role } => {
            let user = db_auth::find_user(&pool, &name).await?.context(format!("no user `{name}`"))?;
            match db_auth::set_role(&pool, user.id, role).await? {
                db_auth::RoleSet::Done | db_auth::RoleSet::Same => {}
                db_auth::RoleSet::LastAdmin => return Err("the last admin must stay an admin".into()),
                db_auth::RoleSet::Missing => return Err(format!("no user `{name}`").into()),
            }
            let (who, now) = (format!("user:{}", user.username), predatarr::now());
            db_auth::audit(&pool, now, "cli", "user_role_changed", Some(&who), json!({ "role": role })).await?;
            eprintln!("`{}` is now {}.", user.username, if role == "admin" { "an admin" } else { "a viewer" });
        }
        UserCommand::List => {
            for u in db_auth::list_users(&pool, predatarr::now(), http::auth::SESSION_IDLE_SECS).await? {
                let last = u.last_login_at.and_then(predatarr::date::format_rfc3339).unwrap_or_else(|| "never".into());
                println!(
                    "{}\t{}\tlast sign-in {}\ttwo-factor {}\t{} session(s)",
                    u.username,
                    if u.viewer { "viewer" } else { "admin" },
                    last,
                    if u.two_factor { "on" } else { "off" },
                    u.sessions
                );
            }
        }
        UserCommand::Rename { name, new_name } => {
            users::validate_username(&new_name)?;
            let user = db_auth::find_user(&pool, &name).await?.context(format!("no user `{name}`"))?;
            match db_auth::rename_user(&pool, user.id, &new_name).await? {
                db_auth::Renamed::Done => {}
                db_auth::Renamed::Taken => return Err(format!("user `{new_name}` already exists").into()),
                db_auth::Renamed::Missing => return Err(format!("no user `{name}`").into()),
            }
            db_auth::audit(
                &pool,
                predatarr::now(),
                "cli",
                "user_renamed",
                Some(&format!("user:{new_name}")),
                json!({ "from": name }),
            )
            .await?;
            eprintln!("Renamed `{name}` to `{new_name}`.");
        }
        UserCommand::Delete { name } => {
            let user = db_auth::find_user(&pool, &name).await?.context(format!("no user `{name}`"))?;
            match db_auth::delete_user(&pool, user.id).await? {
                db_auth::Deleted::Done => {}
                db_auth::Deleted::Last => return Err("the last admin cannot be deleted".into()),
                db_auth::Deleted::Missing => return Err(format!("no user `{name}`").into()),
            }
            db_auth::audit(
                &pool,
                predatarr::now(),
                "cli",
                "user_deleted",
                Some(&format!("user:{}", user.username)),
                json!({}),
            )
            .await?;
            eprintln!("Deleted `{}` and their sessions.", user.username);
        }
        UserCommand::ResetTwoFactor { name } => {
            let user = db_auth::find_user(&pool, &name).await?.context(format!("no user `{name}`"))?;
            let was_on = db_auth::delete_two_factor(&pool, user.id).await?;
            let target = format!("user:{}", user.username);
            db_auth::audit(
                &pool,
                predatarr::now(),
                "cli",
                "two_factor_reset",
                Some(&target),
                json!({ "was_on": was_on }),
            )
            .await?;
            if was_on {
                eprintln!("Two-factor sign-in is off for `{}`.", user.username);
            } else {
                eprintln!("`{}` had no two-factor sign-in.", user.username);
            }
        }
        UserCommand::RemovePasskeys { name } => {
            let user = db_auth::find_user(&pool, &name).await?.context(format!("no user `{name}`"))?;
            let removed = predatarr::db::passkeys::delete_all(&pool, user.id).await?;
            let target = format!("user:{}", user.username);
            db_auth::audit(
                &pool,
                predatarr::now(),
                "cli",
                "passkeys_reset",
                Some(&target),
                json!({ "removed": removed }),
            )
            .await?;
            eprintln!("Removed {removed} passkey(s) of `{}`.", user.username);
        }
    }
    Ok(())
}

/// On a terminal: prompt twice without echo. Otherwise: the first stdin line.
fn read_new_password() -> Result<Zeroizing<String>> {
    if std::io::stdin().is_terminal() {
        let first = predatarr::tty::prompt_secret("Password (12–256 characters): ", users::PASSWORD_MAX * 4 + 2)?;
        let second = predatarr::tty::prompt_secret("Repeat password: ", users::PASSWORD_MAX * 4 + 2)?;
        if *first != *second {
            return Err("the passwords do not match".into());
        }
        return Ok(first);
    }
    let mut line = Zeroizing::new(String::new());
    std::io::stdin().lock().take(users::PASSWORD_MAX as u64 * 4 + 2).read_line(&mut line)?;
    Ok(Zeroizing::new(line.trim_end_matches(['\n', '\r']).to_owned()))
}

/// GET /api/v1/health on the configured bind address (https when TLS is configured).
fn healthcheck() -> Result<()> {
    let bind: SocketAddr = std::env::var("PREDATARR_BIND")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| config::DEFAULT_BIND.into())
        .parse()
        .context("PREDATARR_BIND")?;
    let base = std::env::var("PREDATARR_BASE_PATH").unwrap_or_default();
    let base = base.trim_end_matches('/');
    if !base.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'/' | b'-')) {
        return Err("PREDATARR_BASE_PATH is invalid".into());
    }
    let ip = match bind.ip() {
        IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    let addr = SocketAddr::new(ip, bind.port());
    let path = format!("{base}/api/v1/health");
    // The listener speaks https unless PREDATARR_TLS=off (certificate files or a generated pair).
    let tls = std::env::var("PREDATARR_TLS").map_or(true, |v| v != "off");
    if tls {
        predatarr::tls::install_provider();
    }

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let status_line = rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let stream = tokio::net::TcpStream::connect(addr).await?;
            let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
            let mut buf = Vec::with_capacity(512);
            if tls {
                let connector = tokio_rustls::TlsConnector::from(predatarr::tls::loopback_probe_config());
                let name = rustls::pki_types::ServerName::try_from("localhost").expect("a valid DNS name");
                let mut stream = connector.connect(name, stream).await?;
                stream.write_all(request.as_bytes()).await?;
                // Servers may close without close_notify; the status line is all we need.
                let _ = stream.take(4096).read_to_end(&mut buf).await;
            } else {
                let mut stream = stream;
                stream.write_all(request.as_bytes()).await?;
                stream.take(4096).read_to_end(&mut buf).await?;
            }
            Ok::<_, std::io::Error>(buf)
        })
        .await
    });
    let response = status_line.context("timed out")?.context("connection failed")?;
    if response.starts_with(b"HTTP/1.1 200 ") {
        Ok(())
    } else {
        let _ = std::io::stderr().flush();
        Err(format!("unhealthy response from {addr}").into())
    }
}

fn read_small_file(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).context("cannot be read")?;
    let mut buf = Vec::new();
    file.take(max + 1).read_to_end(&mut buf).context("cannot be read")?;
    if buf.len() as u64 > max {
        return Err("is too large".into());
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    fn parse_str(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn parses_every_command() {
        assert_eq!(parse_str(&["serve"]), Ok(Command::Serve));
        assert_eq!(parse_str(&["healthcheck"]), Ok(Command::Healthcheck));
        assert_eq!(parse_str(&["gen-key"]), Ok(Command::GenKey));
        assert_eq!(parse_str(&["openapi"]), Ok(Command::Openapi));
        assert_eq!(parse_str(&["user", "add", "admin"]), Ok(Command::User(UserCommand::Add { name: "admin".into() })));
        assert_eq!(
            parse_str(&["user", "passwd", "admin"]),
            Ok(Command::User(UserCommand::Passwd { name: "admin".into() }))
        );
        let cert = || Command::GenCert { out: "/tls".into(), hosts: vec!["a.lan".into(), "10.0.0.1".into()] };
        assert_eq!(parse_str(&["gen-cert", "--out", "/tls", "a.lan", "10.0.0.1"]), Ok(cert()));
        assert_eq!(parse_str(&["gen-cert", "a.lan", "--out=/tls", "10.0.0.1"]), Ok(cert()));
        for args in [&["-h"][..], &["--help"], &["help"], &["gen-cert", "--help"], &["user", "add", "-h"]] {
            assert_eq!(parse_str(args), Ok(Command::Help), "{args:?}");
        }
        assert_eq!(parse_str(&["detach", "Sonarr"]), Ok(Command::Detach { instance: "Sonarr".into(), apply: false }));
        assert_eq!(parse_str(&["detach", "2", "--yes"]), Ok(Command::Detach { instance: "2".into(), apply: true }));
        assert_eq!(parse_str(&["-V"]), Ok(Command::Version));
        assert_eq!(parse_str(&["--version"]), Ok(Command::Version));
    }

    #[test]
    fn rejects_malformed_command_lines() {
        for args in [
            &[][..],
            &["nope"],
            &["--verbose"],
            &["Serve"],
            &["serve", "extra"],
            &["-V", "x"],
            &["help", "user"],
            &["user"],
            &["user", "del", "admin"],
            &["user", "add"],
            &["user", "add", "-x"],
            &["user", "add", "admin", "other"],
            &["detach"],
            &["detach", "--yes"],
            &["detach", "Sonarr", "--force"],
            &["detach", "Sonarr", "--yes", "x"],
            &["gen-cert"],
            &["gen-cert", "a.lan"],
            &["gen-cert", "--out", "/tls"],
            &["gen-cert", "a.lan", "--out"],
            &["gen-cert", "--out", "--force", "a.lan"],
            &["gen-cert", "--out=", "a.lan"],
            &["gen-cert", "--out", "/a", "--out=/b", "a.lan"],
            &["gen-cert", "--out", "/tls", "--force", "a.lan"],
        ] {
            assert!(parse_str(args).is_err(), "accepted {args:?}");
        }
    }

    #[test]
    fn names_and_hosts_must_be_utf8_but_the_out_dir_need_not() {
        let bad = || OsString::from_vec(b"caf\xe9".to_vec());
        let os = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
        let err = parse(os(&["user", "add"]).into_iter().chain([bad()])).unwrap_err();
        assert!(err.contains("not valid UTF-8") && err.contains("\\xE9"), "{err}");
        let err = parse(os(&["gen-cert", "--out", "/tls"]).into_iter().chain([bad()])).unwrap_err();
        assert!(err.contains("not valid UTF-8"), "{err}");
        let cert = parse(os(&["gen-cert", "--out"]).into_iter().chain([bad(), "a.lan".into()]));
        assert_eq!(cert, Ok(Command::GenCert { out: bad().into(), hosts: vec!["a.lan".into()] }));
    }

    #[test]
    fn errors_print_with_their_context_and_causes() {
        let io = Err::<(), _>(std::io::Error::other("disk on fire"));
        let e = io.context("opening the database").context("PREDATARR_DATA_DIR").unwrap_err();
        assert_eq!(chain(&e), "PREDATARR_DATA_DIR: opening the database: disk on fire");
        let msg: Result<()> = Err("is too large".into());
        assert_eq!(
            chain(&msg.context("PREDATARR_EXTRA_CA_FILE").unwrap_err()),
            "PREDATARR_EXTRA_CA_FILE: is too large"
        );
        assert_eq!(chain(&None::<()>.context(format!("no user `{}`", "bob")).unwrap_err()), "no user `bob`");
    }
}
