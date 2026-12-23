//! Environment configuration (SPEC §7.4). Everything else lives in SQLite.
//!
//! Errors name the variable and the rule it broke, never the value, so a
//! misplaced secret can't end up in a log.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use axum::http::HeaderName;
use ipnet::IpNet;

use crate::secrets::SecretString;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    Local,
    Proxy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Json,
    Pretty,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: SocketAddr,
    pub data_dir: PathBuf,
    /// Where the library's offline copies are written; may be a mount of its own.
    pub offline_dir: PathBuf,
    pub secret_key: SecretSource,
    /// The key that was in use before this one (`PREDATARR_SECRET_KEY_PREVIOUS(_FILE)`): values sealed
    /// under it still open, and `predatarr rekey` moves them to the current key.
    pub previous_secret_key: Option<SecretSource>,
    pub admin_user: String,
    pub admin_password: Option<SecretSource>,
    pub auth_mode: AuthMode,
    pub trusted_proxies: Vec<IpNet>,
    pub proxy_user_header: HeaderName,
    /// Lowercase `https://host[:port]`, no trailing slash.
    pub public_origin: Option<String>,
    /// `/` or a path without trailing slash, e.g. `/predatarr`.
    pub base_path: String,
    pub tls: TlsMode,
    pub plain_http: PlainHttp,
    pub extra_ca_file: Option<PathBuf>,
    pub log_filter: String,
    pub log_format: LogFormat,
    /// Contact (an address or URL) put into the User-Agent of requests to Wikimedia, as its policy asks.
    pub contact: Option<String>,
    /// Snapshots of the database kept from before a schema change (`PREDATARR_MIGRATION_SNAPSHOTS`, 0–20).
    pub migration_snapshots: u32,
}

/// Plain http on the https port, for the indexer proxy only (docs/specs/indexer-proxy.md §9.4).
#[derive(Debug, Clone)]
pub struct PlainHttp {
    pub enabled: bool,
    /// Peers allowed to use it: private networks by default.
    pub nets: Vec<IpNet>,
}

impl PlainHttp {
    pub const DEFAULT_NETS: &'static str = "127.0.0.0/8,::1/128,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,fc00::/7";

    fn from_env(mode: Option<&str>, nets: Option<&str>) -> Result<Self, ConfigError> {
        let enabled = match mode {
            None | Some("proxy") => true,
            Some("off") => false,
            Some(_) => return Err(err("PREDATARR_PLAIN_HTTP", "must be `proxy` or `off`")),
        };
        let list = nets.unwrap_or(Self::DEFAULT_NETS);
        let nets = parse_cidrs(list).map_err(|_| {
            err("PREDATARR_PLAIN_HTTP_NETS", "must be a comma-separated list of at most 64 IPs or CIDRs")
        })?;
        Ok(Self { enabled, nets })
    }
}

/// A secret given either inline in the environment or as the path of a file holding it.
/// `Debug` never prints the inline value.
#[derive(Debug, Clone)]
pub enum SecretSource {
    File(PathBuf),
    Inline(InlineSecret),
}

#[derive(Clone)]
pub struct InlineSecret(Arc<SecretString>);

impl InlineSecret {
    pub fn new(value: String) -> Self {
        Self(Arc::new(SecretString::from(value)))
    }

    pub fn expose(&self) -> &str {
        self.0.expose_secret()
    }
}

impl std::fmt::Debug for InlineSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InlineSecret([redacted])")
    }
}

/// How the listener gets its transport security.
#[derive(Debug, Clone)]
pub enum TlsMode {
    /// Plain http (`PREDATARR_TLS=off`), for a listener behind a TLS-terminating proxy.
    Off,
    /// No certificate configured: a self-signed pair valid for `hosts` is generated into the
    /// data dir on first start and reused afterwards.
    Auto { hosts: Vec<String> },
    /// Serve https from this PEM certificate chain and private key.
    Files(TlsFiles),
}

impl TlsMode {
    pub fn enabled(&self) -> bool {
        !matches!(self, Self::Off)
    }
}

#[derive(Debug, Clone)]
pub struct TlsFiles {
    pub cert: PathBuf,
    pub key: PathBuf,
}

#[derive(Debug, thiserror::Error)]
#[error("{var}: {reason}")]
pub struct ConfigError {
    pub var: &'static str,
    pub reason: &'static str,
}

fn err(var: &'static str, reason: &'static str) -> ConfigError {
    ConfigError { var, reason }
}

pub const DEFAULT_BIND: &str = "127.0.0.1:9797";
pub const DEFAULT_DATA_DIR: &str = "/data";
const MAX_PATH_LEN: usize = 4096;
const MAX_PASSWORD_LEN: usize = 1024;

/// Headers the proxy user header must never alias.
const RESERVED_HEADERS: &[&str] =
    &["authorization", "content-type", "cookie", "host", "origin", "x-api-key", "x-forwarded-for"];

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Parse from any key lookup; empty values count as unset.
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |k: &str| get(k).filter(|v| !v.is_empty());

        let bind: SocketAddr = match get("PREDATARR_BIND") {
            Some(v) => {
                v.parse().map_err(|_| err("PREDATARR_BIND", "must be a socket address such as 127.0.0.1:9797"))?
            }
            None => DEFAULT_BIND.parse().expect("default bind is valid"),
        };

        let data_dir = path_var(get("PREDATARR_DATA_DIR"), "PREDATARR_DATA_DIR")?
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DATA_DIR));
        let offline_dir = path_var(get("PREDATARR_OFFLINE_DIR"), "PREDATARR_OFFLINE_DIR")?
            .unwrap_or_else(|| data_dir.join("offline"));
        let secret_key = secret_source(&get, "PREDATARR_SECRET_KEY", "PREDATARR_SECRET_KEY_FILE", 64)?.ok_or(err(
            "PREDATARR_SECRET_KEY",
            "or PREDATARR_SECRET_KEY_FILE is required; create a key with `predatarr gen-key`",
        ))?;

        let previous_secret_key =
            secret_source(&get, "PREDATARR_SECRET_KEY_PREVIOUS", "PREDATARR_SECRET_KEY_PREVIOUS_FILE", 64)?;
        let admin_user = get("PREDATARR_ADMIN_USER").unwrap_or_else(|| "admin".into());
        crate::users::validate_username(&admin_user)
            .map_err(|_| err("PREDATARR_ADMIN_USER", "must be 1–256 characters from [A-Za-z0-9._@+-]"))?;
        let admin_password =
            secret_source(&get, "PREDATARR_ADMIN_PASSWORD", "PREDATARR_ADMIN_PASSWORD_FILE", MAX_PASSWORD_LEN)?;

        let auth_mode = match get("PREDATARR_AUTH_MODE").as_deref() {
            None | Some("local") => AuthMode::Local,
            Some("proxy") => AuthMode::Proxy,
            Some(_) => return Err(err("PREDATARR_AUTH_MODE", "must be `local` or `proxy`")),
        };

        let trusted_proxies = match get("PREDATARR_TRUSTED_PROXIES") {
            Some(v) => parse_cidrs(&v)?,
            None => Vec::new(),
        };
        if auth_mode == AuthMode::Proxy && trusted_proxies.is_empty() {
            return Err(err("PREDATARR_TRUSTED_PROXIES", "is required when PREDATARR_AUTH_MODE=proxy"));
        }

        let proxy_user_header = match get("PREDATARR_PROXY_USER_HEADER") {
            Some(v) => {
                let name = HeaderName::try_from(v.as_str())
                    .map_err(|_| err("PREDATARR_PROXY_USER_HEADER", "must be an HTTP header name"))?;
                if RESERVED_HEADERS.contains(&name.as_str()) {
                    return Err(err("PREDATARR_PROXY_USER_HEADER", "must not be a reserved header"));
                }
                name
            }
            None => HeaderName::from_static("remote-user"),
        };

        let public_origin = get("PREDATARR_PUBLIC_ORIGIN")
            .map(|v| parse_origin(&v).ok_or(err("PREDATARR_PUBLIC_ORIGIN", "must look like https://host[:port]")))
            .transpose()?;

        let base_path = match get("PREDATARR_BASE_PATH") {
            Some(v) => {
                parse_base_path(&v).ok_or(err("PREDATARR_BASE_PATH", "must match ^/[a-z0-9_/-]{0,64}$ without `//`"))?
            }
            None => "/".into(),
        };

        let tls = match (
            path_var(get("PREDATARR_TLS_CERT_FILE"), "PREDATARR_TLS_CERT_FILE")?,
            path_var(get("PREDATARR_TLS_KEY_FILE"), "PREDATARR_TLS_KEY_FILE")?,
            get("PREDATARR_TLS").as_deref(),
        ) {
            (None, None, None | Some("auto")) => {
                let mut hosts = parse_tls_hosts(get("PREDATARR_TLS_HOSTS").as_deref())?;
                hosts.extend(["localhost".to_owned(), "127.0.0.1".to_owned(), "::1".to_owned()]);
                if !bind.ip().is_unspecified() {
                    hosts.push(bind.ip().to_string());
                }
                if let Some(origin) = &public_origin {
                    hosts.push(origin_host(origin));
                }
                let mut seen = std::collections::HashSet::new();
                hosts.retain(|h| seen.insert(h.clone()));
                if hosts.len() > crate::tls::MAX_HOSTS {
                    return Err(err("PREDATARR_TLS_HOSTS", "lists too many names for the certificate"));
                }
                TlsMode::Auto { hosts }
            }
            (None, None, Some("off")) => TlsMode::Off,
            (Some(cert), Some(key), None | Some("auto")) => TlsMode::Files(TlsFiles { cert, key }),
            (Some(_), Some(_), Some(_)) => {
                return Err(err("PREDATARR_TLS", "must not be set together with PREDATARR_TLS_CERT_FILE"));
            }
            (None, None, Some(_)) => return Err(err("PREDATARR_TLS", "must be `auto` or `off`")),
            _ => {
                return Err(err(
                    "PREDATARR_TLS_CERT_FILE",
                    "PREDATARR_TLS_CERT_FILE and PREDATARR_TLS_KEY_FILE must be set together",
                ));
            }
        };

        let extra_ca_file = path_var(get("PREDATARR_EXTRA_CA_FILE"), "PREDATARR_EXTRA_CA_FILE")?;

        let log_filter = get("PREDATARR_LOG").unwrap_or_else(|| "info".into());
        if log_filter.len() > 256 {
            return Err(err("PREDATARR_LOG", "must be at most 256 characters"));
        }
        let plain_http =
            PlainHttp::from_env(get("PREDATARR_PLAIN_HTTP").as_deref(), get("PREDATARR_PLAIN_HTTP_NETS").as_deref())?;
        let contact = get("PREDATARR_CONTACT").map(|c| c.trim().to_owned()).filter(|c| !c.is_empty());
        if contact
            .as_deref()
            .is_some_and(|c| c.chars().count() > 128 || c.chars().any(|ch| ch.is_control() || ch == ')' || ch == '('))
        {
            return Err(err(
                "PREDATARR_CONTACT",
                "must be at most 128 characters without parentheses or control characters",
            ));
        }
        let migration_snapshots = parse_migration_snapshots(get("PREDATARR_MIGRATION_SNAPSHOTS").as_deref())?;
        let log_format = match get("PREDATARR_LOG_FORMAT").as_deref() {
            None | Some("json") => LogFormat::Json,
            Some("pretty") => LogFormat::Pretty,
            Some(_) => return Err(err("PREDATARR_LOG_FORMAT", "must be `json` or `pretty`")),
        };

        Ok(Self {
            bind,
            data_dir,
            offline_dir,
            secret_key,
            previous_secret_key,
            admin_user,
            admin_password,
            auth_mode,
            trusted_proxies,
            proxy_user_header,
            public_origin,
            base_path,
            tls,
            plain_http,
            extra_ca_file,
            log_filter,
            log_format,
            contact,
            migration_snapshots,
        })
    }

    /// The data dir must exist and be writable (checked by writing a probe file).
    pub fn check_data_dir(&self) -> Result<(), ConfigError> {
        check_data_dir(&self.data_dir)
    }

    pub fn is_trusted_proxy(&self, ip: IpAddr) -> bool {
        let ip = canonical_ip(ip);
        self.trusted_proxies.iter().any(|net| net.contains(&ip))
    }
}

pub fn check_data_dir(dir: &std::path::Path) -> Result<(), ConfigError> {
    if !dir.is_dir() {
        return Err(err("PREDATARR_DATA_DIR", "must be an existing directory"));
    }
    let probe = dir.join(".predatarr-write-probe");
    std::fs::write(&probe, b"")
        .and_then(|_| std::fs::remove_file(&probe))
        .map_err(|_| err("PREDATARR_DATA_DIR", "must be writable by the predatarr user"))
}

/// `PREDATARR_MIGRATION_SNAPSHOTS` alone, for CLI commands that open the database.
pub fn migration_snapshots_from_env() -> Result<u32, ConfigError> {
    parse_migration_snapshots(std::env::var("PREDATARR_MIGRATION_SNAPSHOTS").ok().filter(|v| !v.is_empty()).as_deref())
}

fn parse_migration_snapshots(v: Option<&str>) -> Result<u32, ConfigError> {
    match v {
        None => Ok(crate::db::snapshot::DEFAULT_KEEP),
        Some(v) => v
            .parse::<u32>()
            .ok()
            .filter(|n| *n <= crate::db::snapshot::MAX_KEEP)
            .ok_or(err("PREDATARR_MIGRATION_SNAPSHOTS", "must be a number from 0 to 20")),
    }
}

/// `PREDATARR_DATA_DIR` alone, for CLI commands that only touch the database.
pub fn data_dir_from_env() -> Result<PathBuf, ConfigError> {
    Ok(path_var(std::env::var("PREDATARR_DATA_DIR").ok().filter(|v| !v.is_empty()), "PREDATARR_DATA_DIR")?
        .unwrap_or_else(|| PathBuf::from(DEFAULT_DATA_DIR)))
}

/// Map IPv4-mapped IPv6 (`::ffff:a.b.c.d`) to IPv4 so CIDR checks see one form.
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

fn path_var(value: Option<String>, var: &'static str) -> Result<Option<PathBuf>, ConfigError> {
    match value {
        None => Ok(None),
        Some(v) if v.len() > MAX_PATH_LEN || v.contains('\0') => Err(err(var, "is not a valid path")),
        Some(v) => Ok(Some(PathBuf::from(v))),
    }
}

/// `inline_var` holds the secret itself, `file_var` the path of a file holding it; at most one.
fn secret_source(
    get: &impl Fn(&str) -> Option<String>,
    inline_var: &'static str,
    file_var: &'static str,
    max_len: usize,
) -> Result<Option<SecretSource>, ConfigError> {
    match (get(inline_var), path_var(get(file_var), file_var)?) {
        (None, None) => Ok(None),
        (Some(_), Some(_)) => Err(err(inline_var, "must not be set together with its _FILE variant")),
        (Some(v), None) if v.len() > max_len => Err(err(inline_var, "is too long")),
        (Some(v), None) => Ok(Some(SecretSource::Inline(InlineSecret::new(v)))),
        (None, Some(path)) => Ok(Some(SecretSource::File(path))),
    }
}

fn parse_tls_hosts(v: Option<&str>) -> Result<Vec<String>, ConfigError> {
    let hosts: Vec<String> =
        v.unwrap_or("").split(',').map(|h| h.trim().to_owned()).filter(|h| !h.is_empty()).collect();
    if hosts.len() > crate::tls::MAX_HOSTS || hosts.iter().any(|h| !valid_tls_host(h)) {
        return Err(err("PREDATARR_TLS_HOSTS", "must be a comma-separated list of DNS names or IP addresses"));
    }
    Ok(hosts)
}

fn valid_tls_host(h: &str) -> bool {
    h.parse::<IpAddr>().is_ok()
        || (h.len() <= 253 && h.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')))
}

/// The host part of an origin already validated by `parse_origin`.
fn origin_host(origin: &str) -> String {
    let authority = origin.trim_start_matches("https://");
    match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or("").to_owned(),
        None => authority.split(':').next().unwrap_or("").to_owned(),
    }
}

fn parse_cidrs(list: &str) -> Result<Vec<IpNet>, ConfigError> {
    let entries: Vec<&str> = list.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if entries.len() > 64 {
        return Err(err("PREDATARR_TRUSTED_PROXIES", "must list at most 64 entries"));
    }
    entries
        .into_iter()
        .map(|e| {
            e.parse::<IpNet>()
                .or_else(|_| e.parse::<IpAddr>().map(IpNet::from))
                .map(|net| net.trunc())
                .map_err(|_| err("PREDATARR_TRUSTED_PROXIES", "must be a comma-separated list of IPs or CIDRs"))
        })
        .collect()
}

fn parse_origin(v: &str) -> Option<String> {
    let v = v.trim_end_matches('/').to_ascii_lowercase();
    let authority = v.strip_prefix("https://")?;
    let (host_ok, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (inner, after) = rest.split_once(']')?;
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':')?),
        };
        (inner.parse::<std::net::Ipv6Addr>().is_ok(), port)
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        let ok = !host.is_empty()
            && host.len() <= 253
            && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
        (ok, port)
    };
    let port_ok = port.is_none_or(|p| p.parse::<u16>().is_ok_and(|n| n > 0));
    (host_ok && port_ok).then_some(v)
}

fn parse_base_path(v: &str) -> Option<String> {
    let ok = v.starts_with('/')
        && v.len() <= 65
        && !v.contains("//")
        && v[1..].bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'/' | b'-'));
    ok.then(|| {
        let trimmed = v.trim_end_matches('/');
        if trimmed.is_empty() { "/".into() } else { trimmed.into() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn parse(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let mut map: HashMap<String, String> =
            [("PREDATARR_SECRET_KEY_FILE".to_string(), "/run/secrets/key".to_string())].into();
        for (k, v) in pairs {
            map.insert(k.to_string(), v.to_string());
        }
        Config::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn defaults() {
        let c = parse(&[]).unwrap();
        assert_eq!(c.bind.to_string(), "127.0.0.1:9797");
        assert_eq!(c.data_dir, PathBuf::from("/data"));
        assert_eq!(c.auth_mode, AuthMode::Local);
        assert_eq!(c.proxy_user_header.as_str(), "remote-user");
        assert_eq!(c.base_path, "/");
        assert_eq!(c.admin_user, "admin");
        assert_eq!(c.log_format, LogFormat::Json);
    }

    #[test]
    fn migration_snapshots_are_a_small_count() {
        assert_eq!(parse(&[]).unwrap().migration_snapshots, 2);
        assert_eq!(parse(&[("PREDATARR_MIGRATION_SNAPSHOTS", "0")]).unwrap().migration_snapshots, 0);
        assert_eq!(parse(&[("PREDATARR_MIGRATION_SNAPSHOTS", "20")]).unwrap().migration_snapshots, 20);
        for bad in ["21", "-1", "two", "1.5"] {
            let e = parse(&[("PREDATARR_MIGRATION_SNAPSHOTS", bad)]).unwrap_err();
            assert_eq!(e.var, "PREDATARR_MIGRATION_SNAPSHOTS", "{bad}");
        }
    }

    #[test]
    fn secret_key_is_required() {
        let e = Config::from_lookup(|_| None).unwrap_err();
        assert_eq!(e.var, "PREDATARR_SECRET_KEY");
    }

    #[test]
    fn secrets_come_from_env_or_file_but_not_both() {
        let key = "a".repeat(64);
        let c = Config::from_lookup(|k| (k == "PREDATARR_SECRET_KEY").then(|| key.clone())).unwrap();
        assert!(matches!(c.secret_key, SecretSource::Inline(ref s) if s.expose() == key));
        assert!(!format!("{c:?}").contains(&key), "the inline key leaked through Debug");
        assert!(parse(&[("PREDATARR_SECRET_KEY", &key)]).is_err());
        assert!(parse(&[("PREDATARR_ADMIN_PASSWORD", "x"), ("PREDATARR_ADMIN_PASSWORD_FILE", "/p")]).is_err());
        assert!(parse(&[("PREDATARR_ADMIN_PASSWORD", &"x".repeat(MAX_PASSWORD_LEN + 1))]).is_err());
        let c = parse(&[("PREDATARR_ADMIN_PASSWORD", "long enough password")]).unwrap();
        assert!(matches!(c.admin_password, Some(SecretSource::Inline(_))));
        assert!(!format!("{c:?}").contains("long enough"));
    }

    #[test]
    fn errors_never_echo_values() {
        let e = parse(&[("PREDATARR_BIND", "hunter2-secret")]).unwrap_err();
        assert!(!e.to_string().contains("hunter2"));
    }

    #[test]
    fn proxy_mode_needs_trusted_proxies() {
        assert!(parse(&[("PREDATARR_AUTH_MODE", "proxy")]).is_err());
        let c =
            parse(&[("PREDATARR_AUTH_MODE", "proxy"), ("PREDATARR_TRUSTED_PROXIES", "10.0.0.0/8, 192.168.1.5,::1")])
                .unwrap();
        assert!(c.is_trusted_proxy("10.1.2.3".parse().unwrap()));
        assert!(c.is_trusted_proxy("::ffff:10.1.2.3".parse().unwrap()));
        assert!(c.is_trusted_proxy("192.168.1.5".parse().unwrap()));
        assert!(!c.is_trusted_proxy("192.168.1.6".parse().unwrap()));
        assert!(parse(&[("PREDATARR_TRUSTED_PROXIES", "10.0.0.0/33")]).is_err());
        assert!(parse(&[("PREDATARR_AUTH_MODE", "none")]).is_err());
    }

    #[test]
    fn proxy_header_cannot_alias_credentials() {
        assert!(parse(&[("PREDATARR_PROXY_USER_HEADER", "X-Api-Key")]).is_err());
        assert!(parse(&[("PREDATARR_PROXY_USER_HEADER", "bad header")]).is_err());
        let c = parse(&[("PREDATARR_PROXY_USER_HEADER", "X-Forwarded-User")]).unwrap();
        assert_eq!(c.proxy_user_header.as_str(), "x-forwarded-user");
    }

    #[test]
    fn public_origin() {
        let ok = |v| parse(&[("PREDATARR_PUBLIC_ORIGIN", v)]).unwrap().public_origin.unwrap();
        assert_eq!(ok("https://Arr.Example.com/"), "https://arr.example.com");
        assert_eq!(ok("https://arr.example.com:8443"), "https://arr.example.com:8443");
        assert_eq!(ok("https://[::1]:9797"), "https://[::1]:9797");
        for bad in [
            "http://arr.example.com",
            "https://",
            "https://a.com/path",
            "https://a.com:0",
            "https://a.com:99999",
            "https://user@a.com",
            "https://::1",
        ] {
            assert!(parse(&[("PREDATARR_PUBLIC_ORIGIN", bad)]).is_err(), "{bad}");
        }
    }

    #[test]
    fn base_path() {
        let ok = |v| parse(&[("PREDATARR_BASE_PATH", v)]).unwrap().base_path;
        assert_eq!(ok("/"), "/");
        assert_eq!(ok("/predatarr/"), "/predatarr");
        assert_eq!(ok("/a/b_c-1"), "/a/b_c-1");
        for bad in ["predatarr", "/Pred", "/a//b", "/a.b", "/\"><script>", &format!("/{}", "a".repeat(65))] {
            assert!(parse(&[("PREDATARR_BASE_PATH", bad)]).is_err(), "{bad}");
        }
    }

    #[test]
    fn tls_files_together_or_not_at_all() {
        assert!(parse(&[("PREDATARR_TLS_CERT_FILE", "/c")]).is_err());
        assert!(parse(&[("PREDATARR_TLS_KEY_FILE", "/k")]).is_err());
        let both = parse(&[("PREDATARR_TLS_CERT_FILE", "/c"), ("PREDATARR_TLS_KEY_FILE", "/k")]).unwrap();
        let TlsMode::Files(tls) = both.tls else { panic!("expected Files") };
        assert_eq!((tls.cert, tls.key), (PathBuf::from("/c"), PathBuf::from("/k")));
        let mixed = [("PREDATARR_TLS_CERT_FILE", "/c"), ("PREDATARR_TLS_KEY_FILE", "/k"), ("PREDATARR_TLS", "off")];
        assert!(parse(&mixed).is_err());
    }

    #[test]
    fn tls_is_generated_unless_turned_off() {
        let TlsMode::Auto { hosts } = parse(&[]).unwrap().tls else { panic!("expected Auto") };
        assert_eq!(hosts, ["localhost", "127.0.0.1", "::1"]);
        let c = parse(&[
            ("PREDATARR_BIND", "192.168.1.2:9797"),
            ("PREDATARR_PUBLIC_ORIGIN", "https://Predatarr.lan:9797/"),
            ("PREDATARR_TLS_HOSTS", "nas.lan, 192.168.1.2"),
        ])
        .unwrap();
        let TlsMode::Auto { hosts } = c.tls else { panic!("expected Auto") };
        assert_eq!(hosts, ["nas.lan", "192.168.1.2", "localhost", "127.0.0.1", "::1", "predatarr.lan"]);
        assert!(!parse(&[("PREDATARR_TLS", "off")]).unwrap().tls.enabled());
        assert!(parse(&[("PREDATARR_TLS", "maybe")]).is_err());
        assert!(parse(&[("PREDATARR_TLS_HOSTS", "bad host")]).is_err());
    }

    #[test]
    fn enums_and_lengths() {
        assert!(parse(&[("PREDATARR_LOG_FORMAT", "xml")]).is_err());
        assert!(parse(&[("PREDATARR_LOG", &"x".repeat(257))]).is_err());
        assert!(parse(&[("PREDATARR_ADMIN_USER", "bad user")]).is_err());
        assert!(parse(&[("PREDATARR_BIND", "localhost")]).is_err());
        assert_eq!(parse(&[("PREDATARR_LOG_FORMAT", "pretty")]).unwrap().log_format, LogFormat::Pretty);
    }

    #[test]
    fn data_dir_must_be_writable() {
        let dir = crate::testutil::tempdir().unwrap();
        assert!(check_data_dir(dir.path()).is_ok());
        assert!(check_data_dir(&dir.path().join("missing")).is_err());
    }
}
