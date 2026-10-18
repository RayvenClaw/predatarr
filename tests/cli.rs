//! The binary's subcommands: gen-key, user add/passwd, serve + healthcheck.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_predatarr");

fn run(args: &[&str], envs: &[(&str, &Path)], stdin: &str) -> Output {
    let mut child = Command::new(BIN)
        .args(args)
        .env_clear()
        .envs(envs.iter().map(|(k, v)| (k, v.as_os_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

async fn usernames(data: &Path) -> Vec<String> {
    let pool = predatarr::db::open(data).await.unwrap();
    sqlx::query_scalar(r#"SELECT username FROM "user" ORDER BY id"#).fetch_all(&pool).await.unwrap()
}

#[test]
fn gen_key_prints_a_loadable_key() {
    let out = run(&["gen-key"], &[], "");
    assert!(out.status.success());
    let key = String::from_utf8(out.stdout).unwrap();
    assert!(predatarr::secrets::SecretKey::from_hex(key.trim()).is_ok());
    assert_ne!(key, String::from_utf8(run(&["gen-key"], &[], "").stdout).unwrap());
}

#[tokio::test]
async fn user_add_and_passwd() {
    let data = tempfile::tempdir().unwrap();
    let env = [("PREDATARR_DATA_DIR", data.path())];

    let short = run(&["user", "add", "admin"], &env, "short\n");
    assert!(!short.status.success());
    assert!(String::from_utf8_lossy(&short.stderr).contains("12–256"));
    let bad_name = run(&["user", "add", "bad name"], &env, "long enough password\n");
    assert!(!bad_name.status.success());

    assert!(run(&["user", "add", "admin"], &env, "long enough password\n").status.success());
    let dup = run(&["user", "add", "Admin"], &env, "long enough password\n");
    assert!(!dup.status.success());
    assert!(String::from_utf8_lossy(&dup.stderr).contains("already exists"));
    assert_eq!(usernames(data.path()).await, ["admin"]);

    assert!(run(&["user", "passwd", "admin"], &env, "another long password\n").status.success());
    assert!(!run(&["user", "passwd", "nobody"], &env, "another long password\n").status.success());
}

#[test]
fn serve_refuses_to_start_without_a_valid_key_file() {
    let data = tempfile::tempdir().unwrap();
    let missing = run(&["serve"], &[("PREDATARR_DATA_DIR", data.path())], "");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("PREDATARR_SECRET_KEY_FILE"));

    let key = data.path().join("key");
    std::fs::write(&key, "not-a-key-hunter2").unwrap();
    let bad = run(&["serve"], &[("PREDATARR_DATA_DIR", data.path()), ("PREDATARR_SECRET_KEY_FILE", &key)], "");
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("64 hex"), "{stderr}");
    assert!(!stderr.contains("hunter2"), "the key file content leaked: {stderr}");
}

#[tokio::test]
async fn serve_bootstraps_the_admin_and_passes_healthcheck() {
    let data = tempfile::tempdir().unwrap();
    let secrets = tempfile::tempdir().unwrap();
    let key = secrets.path().join("key");
    let password = secrets.path().join("admin_password");
    std::fs::write(&key, predatarr::secrets::generate_key_hex()).unwrap();
    std::fs::write(&password, "bootstrap password\n").unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let bind = format!("127.0.0.1:{port}");
    let bind = Path::new(&bind);
    let env = [
        ("PREDATARR_DATA_DIR", data.path()),
        ("PREDATARR_SECRET_KEY_FILE", key.as_path()),
        ("PREDATARR_ADMIN_PASSWORD_FILE", password.as_path()),
        ("PREDATARR_BIND", bind),
    ];

    // Nothing listens yet.
    assert!(!run(&["healthcheck"], &env, "").status.success());

    let mut server = Command::new(BIN)
        .arg("serve")
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v.as_os_str())))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let healthy = loop {
        if run(&["healthcheck"], &env, "").status.success() {
            break true;
        }
        if Instant::now() > deadline || server.try_wait().unwrap().is_some() {
            break false;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    server.kill().unwrap();
    let out = server.wait_with_output().unwrap();
    let logs = String::from_utf8_lossy(&out.stderr);
    assert!(healthy, "server never became healthy: {logs}");
    assert!(!logs.contains("bootstrap password"), "the password leaked into the logs");
    // JSON logs by default.
    assert!(logs.lines().next().is_some_and(|l| l.starts_with('{')), "{logs}");
    assert_eq!(usernames(data.path()).await, ["admin"]);
}
