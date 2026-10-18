//! CLI: serve | healthcheck | user add <name> | user passwd <name> | gen-key

use std::io::{BufRead, IsTerminal, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, bail};
use clap::{Parser, Subcommand};
use predatarr::arr::HttpClient;
use predatarr::config::{self, Config, LogFormat};
use predatarr::db::{self, auth as db_auth};
use predatarr::http::{self, AppState};
use predatarr::secrets::{self, SecretKey};
use predatarr::users;
use secrecy::zeroize::Zeroizing;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The image ships the GUI here (SPEC §10).
const WEB_DIR: &str = "/web";
const MAX_PASSWORD_FILE: u64 = 1024;

#[derive(Parser)]
#[command(name = "predatarr", version, about = "Language-aware hunting for Radarr and Sonarr")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server.
    Serve,
    /// Exit 0 if the local server answers /api/v1/health (container HEALTHCHECK).
    Healthcheck,
    /// Manage local users.
    User {
        #[command(subcommand)]
        command: UserCommand,
    },
    /// Print a new secret key (64 hex chars) for PREDATARR_SECRET_KEY_FILE.
    GenKey,
    /// Print the HTTP API's OpenAPI document (the web GUI's types come from it).
    Openapi,
}

#[derive(Subcommand)]
enum UserCommand {
    /// Create a user. The password is read from stdin (no echo on a terminal).
    Add { name: String },
    /// Set a user's password and revoke all their sessions.
    Passwd { name: String },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::GenKey => {
            println!("{}", secrets::generate_key_hex());
            Ok(())
        }
        Command::Openapi => {
            match predatarr::http::openapi().to_pretty_json() {
                Ok(json) => println!("{json}"),
                Err(e) => eprintln!("predatarr: {e}"),
            }
            Ok(())
        }
        Command::Healthcheck => healthcheck(),
        Command::User { command } => runtime().and_then(|rt| rt.block_on(user_command(command))),
        Command::Serve => runtime().and_then(|rt| rt.block_on(serve())),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("predatarr: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread().enable_all().build()?)
}

fn init_tracing(cfg: &Config) {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::{Layer, fmt};

    let filter = tracing_subscriber::EnvFilter::try_new(&cfg.log_filter).unwrap_or_else(|_| "info".into());
    let output = match cfg.log_format {
        LogFormat::Json => fmt::layer()
            .json()
            .flatten_event(true)
            .with_current_span(true)
            .with_span_list(false)
            .with_writer(std::io::stderr)
            .boxed(),
        LogFormat::Pretty => fmt::layer().with_writer(std::io::stderr).boxed(),
    };
    // The ring buffer sees the same filtered events as stderr.
    tracing_subscriber::registry().with(filter).with(output).with(predatarr::logs::BufferLayer).init();
}

async fn serve() -> anyhow::Result<()> {
    let cfg = Config::from_env()?;
    init_tracing(&cfg);
    cfg.check_data_dir()?;
    let key = SecretKey::load(&cfg.secret_key_file).context("PREDATARR_SECRET_KEY_FILE")?;
    let pool = db::open(&cfg.data_dir).await.context("opening the database")?;
    bootstrap_admin(&cfg, &pool).await?;

    let extra_ca = match &cfg.extra_ca_file {
        Some(path) => Some(read_small_file(path, 4 * 1024 * 1024).context("PREDATARR_EXTRA_CA_FILE")?),
        None => None,
    };
    let http_client = HttpClient::new(extra_ca.as_deref()).map_err(anyhow::Error::msg)?;

    let bind = cfg.bind;
    let state = tokio::task::spawn_blocking(move || AppState::new(pool, cfg, key, http_client)).await?;
    tokio::spawn(purge_sessions(state.db.clone()));
    state.hunt.start_all().await.context("starting instance workers")?;
    state.discover.start();
    let web_dir = Path::new(WEB_DIR);
    let app = http::router(state, web_dir.is_dir().then_some(web_dir));

    let listener = tokio::net::TcpListener::bind(bind).await.with_context(|| format!("binding {bind}"))?;
    tracing::info!(%bind, version = env!("CARGO_PKG_VERSION"), "listening");
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await?;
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
        if let Err(e) = db_auth::purge_sessions(&pool, predatarr::now(), http::auth::SESSION_IDLE_SECS).await {
            tracing::warn!(error = %e, "purging expired sessions failed");
        }
    }
}

/// Create the first user from PREDATARR_ADMIN_PASSWORD_FILE, only while none exists.
async fn bootstrap_admin(cfg: &Config, pool: &sqlx::SqlitePool) -> anyhow::Result<()> {
    if db_auth::count_users(pool).await? > 0 {
        return Ok(());
    }
    let Some(path) = &cfg.admin_password_file else {
        tracing::warn!("no user exists; create one with `predatarr user add <name>` or PREDATARR_ADMIN_PASSWORD_FILE");
        return Ok(());
    };
    let password = read_password_file(path).context("PREDATARR_ADMIN_PASSWORD_FILE")?;
    create_user(pool, &cfg.admin_user, password, "bootstrap").await?;
    tracing::info!(username = %cfg.admin_user, "created the admin user from PREDATARR_ADMIN_PASSWORD_FILE");
    Ok(())
}

fn read_password_file(path: &Path) -> anyhow::Result<Zeroizing<String>> {
    let file = std::fs::File::open(path).context("cannot be read")?;
    let mut raw = Zeroizing::new(String::new());
    file.take(MAX_PASSWORD_FILE + 1).read_to_string(&mut raw).context("cannot be read")?;
    if raw.len() as u64 > MAX_PASSWORD_FILE {
        bail!("is too large");
    }
    Ok(Zeroizing::new(raw.trim_end_matches(['\n', '\r']).to_owned()))
}

async fn create_user(
    pool: &sqlx::SqlitePool,
    name: &str,
    password: Zeroizing<String>,
    actor: &str,
) -> anyhow::Result<()> {
    users::validate_username(name).map_err(anyhow::Error::msg)?;
    users::validate_password(&password).map_err(anyhow::Error::msg)?;
    let hash = tokio::task::spawn_blocking(move || users::hash_password(&password)).await?;
    let now = predatarr::now();
    if db_auth::insert_user(pool, name, &hash, now).await?.is_none() {
        bail!("user `{name}` already exists");
    }
    db_auth::audit(pool, now, actor, "user_created", Some(&format!("user:{name}")), json!({})).await?;
    Ok(())
}

async fn user_command(command: UserCommand) -> anyhow::Result<()> {
    let data_dir = config::data_dir_from_env()?;
    config::check_data_dir(&data_dir)?;
    let pool = db::open(&data_dir).await.context("opening the database")?;
    match command {
        UserCommand::Add { name } => {
            users::validate_username(&name).map_err(anyhow::Error::msg)?;
            let password = read_new_password()?;
            create_user(&pool, &name, password, "cli").await?;
            eprintln!("Created user `{name}`.");
        }
        UserCommand::Passwd { name } => {
            let user = db_auth::find_user(&pool, &name).await?.with_context(|| format!("no user `{name}`"))?;
            let password = read_new_password()?;
            users::validate_password(&password).map_err(anyhow::Error::msg)?;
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
    }
    Ok(())
}

/// On a terminal: prompt twice without echo. Otherwise: the first stdin line.
fn read_new_password() -> anyhow::Result<Zeroizing<String>> {
    if std::io::stdin().is_terminal() {
        let first = Zeroizing::new(rpassword::prompt_password("Password (12–256 characters): ")?);
        let second = Zeroizing::new(rpassword::prompt_password("Repeat password: ")?);
        if *first != *second {
            bail!("the passwords do not match");
        }
        return Ok(first);
    }
    let mut line = Zeroizing::new(String::new());
    std::io::stdin().lock().take(users::PASSWORD_MAX as u64 * 4 + 2).read_line(&mut line)?;
    Ok(Zeroizing::new(line.trim_end_matches(['\n', '\r']).to_owned()))
}

/// GET /api/v1/health on the configured bind address over plain HTTP/1.1.
fn healthcheck() -> anyhow::Result<()> {
    let bind: SocketAddr = std::env::var("PREDATARR_BIND")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| config::DEFAULT_BIND.into())
        .parse()
        .context("PREDATARR_BIND")?;
    let base = std::env::var("PREDATARR_BASE_PATH").unwrap_or_default();
    let base = base.trim_end_matches('/');
    if !base.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'/' | b'-')) {
        bail!("PREDATARR_BASE_PATH is invalid");
    }
    let ip = match bind.ip() {
        IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    let addr = SocketAddr::new(ip, bind.port());
    let path = format!("{base}/api/v1/health");

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let status_line = rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut stream = tokio::net::TcpStream::connect(addr).await?;
            let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
            stream.write_all(request.as_bytes()).await?;
            let mut buf = Vec::with_capacity(512);
            stream.take(4096).read_to_end(&mut buf).await?;
            Ok::<_, std::io::Error>(buf)
        })
        .await
    });
    let response = status_line.context("timed out")?.context("connection failed")?;
    if response.starts_with(b"HTTP/1.1 200 ") {
        Ok(())
    } else {
        let _ = std::io::stderr().flush();
        bail!("unhealthy response from {addr}")
    }
}

fn read_small_file(path: &Path, max: u64) -> anyhow::Result<Vec<u8>> {
    let file = std::fs::File::open(path).context("cannot be read")?;
    let mut buf = Vec::new();
    file.take(max + 1).read_to_end(&mut buf).context("cannot be read")?;
    if buf.len() as u64 > max {
        bail!("is too large");
    }
    Ok(buf)
}
