//! Environment configuration (SPEC §7.4). Everything else lives in SQLite.
//!
//! Errors name the variable and the rule it broke, never the value, so a
//! misplaced secret can't end up in a log.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use axum::http::HeaderName;
use ipnet::IpNet;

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
    pub secret_key_file: PathBuf,
    pub admin_user: String,
    pub admin_password_file: Option<PathBuf>,
    pub auth_mode: AuthMode,
    pub trusted_proxies: Vec<IpNet>,
    pub proxy_user_header: HeaderName,
    /// Lowercase `https://host[:port]`, no trailing slash.
    pub public_origin: Option<String>,
    /// `/` or a path without trailing slash, e.g. `/predatarr`.
    pub base_path: String,
    pub extra_ca_file: Option<PathBuf>,
    pub log_filter: String,
    pub log_format: LogFormat,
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

        let bind = match get("PREDATARR_BIND") {
            Some(v) => {
                v.parse().map_err(|_| err("PREDATARR_BIND", "must be a socket address such as 127.0.0.1:9797"))?
            }
            None => DEFAULT_BIND.parse().expect("default bind is valid"),
        };

        let data_dir = path_var(get("PREDATARR_DATA_DIR"), "PREDATARR_DATA_DIR")?
            .unwrap_or_else(|| PathBuf::from(DEFAULT_DATA_DIR));
        let secret_key_file = path_var(get("PREDATARR_SECRET_KEY_FILE"), "PREDATARR_SECRET_KEY_FILE")?
            .ok_or(err("PREDATARR_SECRET_KEY_FILE", "is required; create one with `predatarr gen-key`"))?;

        let admin_user = get("PREDATARR_ADMIN_USER").unwrap_or_else(|| "admin".into());
        crate::users::validate_username(&admin_user)
            .map_err(|_| err("PREDATARR_ADMIN_USER", "must be 1–64 characters from [A-Za-z0-9._-]"))?;
        let admin_password_file = path_var(get("PREDATARR_ADMIN_PASSWORD_FILE"), "PREDATARR_ADMIN_PASSWORD_FILE")?;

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

        match (get("PREDATARR_TLS_CERT_FILE"), get("PREDATARR_TLS_KEY_FILE")) {
            (None, None) => {}
            (Some(_), Some(_)) => {
                return Err(err(
                    "PREDATARR_TLS_CERT_FILE",
                    "in-process TLS is not available yet; terminate TLS at a reverse proxy",
                ));
            }
            _ => {
                return Err(err(
                    "PREDATARR_TLS_CERT_FILE",
                    "PREDATARR_TLS_CERT_FILE and PREDATARR_TLS_KEY_FILE must be set together",
                ));
            }
        }

        let extra_ca_file = path_var(get("PREDATARR_EXTRA_CA_FILE"), "PREDATARR_EXTRA_CA_FILE")?;

        let log_filter = get("PREDATARR_LOG").unwrap_or_else(|| "info".into());
        if log_filter.len() > 256 {
            return Err(err("PREDATARR_LOG", "must be at most 256 characters"));
        }
        let log_format = match get("PREDATARR_LOG_FORMAT").as_deref() {
            None | Some("json") => LogFormat::Json,
            Some("pretty") => LogFormat::Pretty,
            Some(_) => return Err(err("PREDATARR_LOG_FORMAT", "must be `json` or `pretty`")),
        };

        Ok(Self {
            bind,
            data_dir,
            secret_key_file,
            admin_user,
            admin_password_file,
            auth_mode,
            trusted_proxies,
            proxy_user_header,
            public_origin,
            base_path,
            extra_ca_file,
            log_filter,
            log_format,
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
    fn secret_key_file_is_required() {
        let e = Config::from_lookup(|_| None).unwrap_err();
        assert_eq!(e.var, "PREDATARR_SECRET_KEY_FILE");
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
        let dir = tempfile::tempdir().unwrap();
        assert!(check_data_dir(dir.path()).is_ok());
        assert!(check_data_dir(&dir.path().join("missing")).is_err());
    }
}
