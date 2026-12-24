//! The binary's subcommands: gen-key, gen-cert, user add/passwd, serve + healthcheck, usage errors.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use predatarr::testutil::tempdir;

const BIN: &str = env!("CARGO_BIN_EXE_predatarr");

/// How long a test waits for `serve` to answer its healthcheck. A fresh database runs a VACUUM and
/// every migration first; on a loaded CI runner with a slow disk that took about 20 s, while the
/// tests run beside each other. The wait ends as soon as the server answers.
const STARTUP: Duration = Duration::from_secs(180);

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

#[test]
fn help_version_and_usage_errors() {
    let help = run(&["--help"], &[], "");
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    for command in [
        "serve",
        "healthcheck",
        "user add <NAME>",
        "user passwd <NAME>",
        "user reset-2fa <NAME>",
        "user list",
        "user rename <NAME>",
        "user delete <NAME>",
        "restore <SNAPSHOT>",
        "gen-key",
        "gen-cert --out",
        "openapi",
    ] {
        assert!(text.contains(command), "{command} is missing from the help: {text}");
    }
    let version = run(&["-V"], &[], "");
    assert!(version.status.success());
    assert_eq!(String::from_utf8(version.stdout).unwrap(), format!("predatarr {}\n", env!("CARGO_PKG_VERSION")));

    // Usage errors exit 2 with a short usage on stderr, like clap did.
    for args in [&[][..], &["frobnicate"], &["serve", "--verbose"], &["gen-cert", "x.lan"], &["user", "add"]] {
        let out = run(args, &[], "");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.starts_with("predatarr: ") && stderr.contains("Usage: predatarr"), "{args:?}: {stderr}");
    }
}

#[tokio::test]
async fn user_add_and_passwd() {
    let data = tempdir().unwrap();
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
    let data = tempdir().unwrap();
    let missing = run(&["serve"], &[("PREDATARR_DATA_DIR", data.path())], "");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("PREDATARR_SECRET_KEY"));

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
    let data = tempdir().unwrap();
    let secrets = tempdir().unwrap();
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
        ("PREDATARR_TLS", Path::new("off")),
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
    let deadline = Instant::now() + STARTUP;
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

#[test]
fn gen_cert_writes_a_private_key_and_never_overwrites() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let out = run(&["gen-cert", "--out", dir.path().to_str().unwrap(), "192.168.1.2", "predatarr.lan"], &[], "");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(std::fs::metadata(dir.path().join("key.pem")).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(std::fs::read_to_string(dir.path().join("cert.pem")).unwrap().contains("BEGIN CERTIFICATE"));
    let again = run(&["gen-cert", "--out", dir.path().to_str().unwrap(), "x.lan"], &[], "");
    assert!(!again.status.success());
    assert!(!run(&["gen-cert", "--out", dir.path().to_str().unwrap()], &[], "").status.success());
}

/// Run `predatarr serve` with a certificate, wait for the healthcheck, send one plain-HTTP
/// request for `path` and return what came back (empty if nothing) with the server's logs.
fn plain_request_to_tls_server(extra: &[(&str, &str)], path: &str) -> Vec<u8> {
    use std::io::Read;
    let data = tempdir().unwrap();
    let secrets = tempdir().unwrap();
    let key = secrets.path().join("key");
    std::fs::write(&key, predatarr::secrets::generate_key_hex()).unwrap();
    assert!(run(&["gen-cert", "--out", secrets.path().to_str().unwrap(), "127.0.0.1"], &[], "").status.success());
    let (cert_pem, key_pem) = (secrets.path().join("cert.pem"), secrets.path().join("key.pem"));
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let bind = format!("127.0.0.1:{port}");
    let bind = Path::new(&bind);
    let env = [
        ("PREDATARR_DATA_DIR", data.path()),
        ("PREDATARR_SECRET_KEY_FILE", key.as_path()),
        ("PREDATARR_BIND", bind),
        ("PREDATARR_TLS_CERT_FILE", cert_pem.as_path()),
        ("PREDATARR_TLS_KEY_FILE", key_pem.as_path()),
    ];
    let mut server = Command::new(BIN)
        .arg("serve")
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v.as_os_str())))
        .envs(extra.iter().copied())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let healthcheck_env: Vec<(&str, &Path)> = env.to_vec();
    let deadline = Instant::now() + STARTUP;
    let healthy = loop {
        if run(&["healthcheck"], &healthcheck_env, "").status.success() {
            break true;
        }
        if Instant::now() > deadline || server.try_wait().unwrap().is_some() {
            break false;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !healthy {
        server.kill().unwrap();
        let out = server.wait_with_output().unwrap();
        panic!("server never became healthy over TLS: {}", String::from_utf8_lossy(&out.stderr));
    }
    let mut plain = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    plain.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    plain.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut reply = Vec::new();
    let _ = plain.read_to_end(&mut reply);
    server.kill().unwrap();
    server.wait().unwrap();
    reply
}

#[test]
fn serve_over_tls_passes_the_healthcheck_and_plain_http_reaches_only_the_proxy() {
    // The shared port answers plain http too (docs/specs/indexer-proxy.md §9.4), but never with the
    // API or the GUI.
    for path in ["/api/v1/instances", "/"] {
        let reply = plain_request_to_tls_server(&[], path);
        let text = String::from_utf8_lossy(&reply);
        assert!(text.starts_with("HTTP/1.1 421"), "{path}: {text}");
        assert!(text.contains("https_required"));
    }
    let health = plain_request_to_tls_server(&[], "/api/v1/health");
    assert!(String::from_utf8_lossy(&health).starts_with("HTTP/1.1 200"));
}

#[test]
fn serve_over_tls_speaks_only_tls_when_plain_http_is_off() {
    let reply = plain_request_to_tls_server(&[("PREDATARR_PLAIN_HTTP", "off")], "/api/v1/health");
    assert!(!reply.starts_with(b"HTTP/"), "plain HTTP was answered on the TLS port");
    let outside = plain_request_to_tls_server(&[("PREDATARR_PLAIN_HTTP_NETS", "10.0.0.0/8")], "/api/v1/health");
    assert!(!outside.starts_with(b"HTTP/"), "a peer outside the networks was answered");
}

#[test]
fn serve_rejects_bad_plain_http_settings() {
    let data = tempdir().unwrap();
    let secrets = tempdir().unwrap();
    let key = secrets.path().join("key");
    std::fs::write(&key, predatarr::secrets::generate_key_hex()).unwrap();
    for (name, value) in [("PREDATARR_PLAIN_HTTP", "yes"), ("PREDATARR_PLAIN_HTTP_NETS", "not-a-net")] {
        let out = Command::new(BIN)
            .arg("serve")
            .env_clear()
            .env("PREDATARR_DATA_DIR", data.path())
            .env("PREDATARR_SECRET_KEY_FILE", &key)
            .env(name, value)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(name), "{}", String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn serve_refuses_an_unreadable_tls_pair() {
    let data = tempdir().unwrap();
    let secrets = tempdir().unwrap();
    let key = secrets.path().join("key");
    std::fs::write(&key, predatarr::secrets::generate_key_hex()).unwrap();
    let junk = secrets.path().join("junk.pem");
    std::fs::write(&junk, "not pem").unwrap();
    let env = [
        ("PREDATARR_DATA_DIR", data.path()),
        ("PREDATARR_SECRET_KEY_FILE", key.as_path()),
        ("PREDATARR_BIND", Path::new("127.0.0.1:0")),
        ("PREDATARR_TLS_CERT_FILE", junk.as_path()),
        ("PREDATARR_TLS_KEY_FILE", junk.as_path()),
    ];
    let out = run(&["serve"], &env, "");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("PREDATARR_TLS_CERT_FILE"));
}

#[tokio::test]
async fn serve_takes_secrets_from_env_and_generates_its_own_certificate() {
    use std::os::unix::fs::PermissionsExt;
    let data = tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let bind = format!("127.0.0.1:{port}");
    let key = predatarr::secrets::generate_key_hex();
    let env = [
        ("PREDATARR_DATA_DIR", data.path()),
        ("PREDATARR_SECRET_KEY", Path::new(&key)),
        ("PREDATARR_ADMIN_PASSWORD", Path::new("env bootstrap password")),
        ("PREDATARR_BIND", Path::new(&bind)),
    ];
    let mut server = Command::new(BIN)
        .arg("serve")
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v.as_os_str())))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + STARTUP;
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
    assert!(healthy, "server never became healthy over its generated certificate: {logs}");
    assert!(!logs.contains("env bootstrap password") && !logs.contains(&key), "a secret leaked into the logs");
    assert_eq!(usernames(data.path()).await, ["admin"]);
    let tls = data.path().join("tls");
    assert!(tls.join("cert.pem").is_file());
    assert_eq!(std::fs::metadata(tls.join("key.pem")).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn serve_rejects_a_malformed_key_from_env_without_echoing_it() {
    let data = tempdir().unwrap();
    let out = run(
        &["serve"],
        &[("PREDATARR_DATA_DIR", data.path()), ("PREDATARR_SECRET_KEY", Path::new("not-a-key-hunter2"))],
        "",
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("PREDATARR_SECRET_KEY") && stderr.contains("64 hex"), "{stderr}");
    assert!(!stderr.contains("hunter2"), "{stderr}");
}

#[tokio::test]
async fn user_list_rename_and_delete() {
    let data = tempdir().unwrap();
    let env = [("PREDATARR_DATA_DIR", data.path())];
    assert!(run(&["user", "add", "admin"], &env, "long enough password\n").status.success());
    let bob = run(&["user", "add", "bob"], &env, "another long password\n");
    assert!(bob.status.success(), "{}", String::from_utf8_lossy(&bob.stderr));

    let list = run(&["user", "list"], &env, "");
    assert!(list.status.success());
    let out = String::from_utf8(list.stdout).unwrap();
    assert!(out.contains("admin\tlast sign-in never\ttwo-factor off\t0 session(s)"), "{out}");
    assert!(out.contains("bob\t"), "{out}");
    assert!(!out.contains("argon2"), "no hashes: {out}");

    let taken = run(&["user", "rename", "bob", "ADMIN"], &env, "");
    assert!(!taken.status.success() && String::from_utf8_lossy(&taken.stderr).contains("already exists"));
    assert!(run(&["user", "rename", "bob", "robert"], &env, "").status.success());
    assert!(!run(&["user", "rename", "nobody", "x"], &env, "").status.success());
    assert_eq!(usernames(data.path()).await, ["admin", "robert"]);

    assert!(run(&["user", "delete", "robert"], &env, "").status.success());
    let last = run(&["user", "delete", "admin"], &env, "");
    assert!(!last.status.success() && String::from_utf8_lossy(&last.stderr).contains("last admin"));

    // A viewer only watches; the last admin stays one.
    assert!(run(&["user", "add", "kid"], &env, "another long password\n").status.success());
    assert!(run(&["user", "role", "kid", "viewer"], &env, "").status.success());
    let out = String::from_utf8(run(&["user", "list"], &env, "").stdout).unwrap();
    assert!(out.contains("kid\tviewer\t") && out.contains("admin\tadmin\t"), "{out}");
    let demoted = run(&["user", "role", "admin", "viewer"], &env, "");
    assert!(!demoted.status.success() && String::from_utf8_lossy(&demoted.stderr).contains("last admin"));
    assert_eq!(run(&["user", "role", "kid", "owner"], &env, "").status.code(), Some(2));
    assert!(run(&["user", "delete", "kid"], &env, "").status.success());
    assert!(!run(&["user", "delete", "robert"], &env, "").status.success(), "already gone");
    assert_eq!(usernames(data.path()).await, ["admin"]);
    for args in [&["user", "rename", "a"][..], &["user", "delete"], &["user", "list", "x"]] {
        assert_eq!(run(args, &env, "").status.code(), Some(2), "{args:?}");
    }
}
