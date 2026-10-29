//! Validation of Usenet provider settings. Every field comes from an HTTP request, so each is
//! checked for type, length and range before it is stored or used to open a connection.

use std::net::IpAddr;

use super::connect::tls_config;

pub const NAME_MAX: usize = 64;
pub const HOST_MAX: usize = 253;
/// Longest user name or password, in bytes (the NNTP command limit).
pub const CREDENTIAL_MAX: usize = 256;
pub const CA_MAX: usize = 64 * 1024;

pub fn name(s: &str) -> Result<&str, &'static str> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > NAME_MAX || s.chars().any(char::is_control) {
        return Err("Name must be 1–64 characters without control characters.");
    }
    Ok(s)
}

/// A DNS name or an IP address; no scheme, port, path or credentials.
pub fn host(s: &str) -> Result<&str, &'static str> {
    const BAD: &str = "Host must be a DNS name or an IP address, without scheme, port or path.";
    let s = s.trim();
    if s.is_empty() || s.len() > HOST_MAX {
        return Err(BAD);
    }
    if s.parse::<IpAddr>().is_ok() {
        return Ok(s);
    }
    let s = s.strip_suffix('.').unwrap_or(s);
    let labels: Vec<&str> = s.split('.').collect();
    let label_ok = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    // "999.1.1.1" is not a name either.
    let all_numeric = labels.iter().all(|l| l.bytes().all(|b| b.is_ascii_digit()));
    if labels.iter().all(label_ok) && !all_numeric { Ok(s) } else { Err(BAD) }
}

pub fn port(p: i64) -> Result<u16, &'static str> {
    u16::try_from(p).ok().filter(|p| *p > 0).ok_or("Port must be between 1 and 65535.")
}

/// A user name or password: 1–256 bytes, no control characters. Not trimmed (a password may
/// start or end with a space).
pub fn credential(s: &str, what: &'static str) -> Result<(), &'static str> {
    if s.is_empty() || s.len() > CREDENTIAL_MAX || s.chars().any(char::is_control) {
        return Err(match what {
            "password" => "Password must be 1–256 bytes without control characters.",
            _ => "User name must be 1–256 bytes without control characters.",
        });
    }
    Ok(())
}

pub fn connections(n: i64) -> Result<i64, &'static str> {
    if (1..=100).contains(&n) { Ok(n) } else { Err("Connections must be between 1 and 100.") }
}

pub fn pipeline_depth(n: i64) -> Result<i64, &'static str> {
    if (1..=4).contains(&n) { Ok(n) } else { Err("Pipeline depth must be between 1 and 4.") }
}

pub fn priority(n: i64) -> Result<i64, &'static str> {
    if matches!(n, 0 | 1) { Ok(n) } else { Err("Priority must be 0 (primary) or 1 (backup).") }
}

/// Optional extra CA: PEM of at most 64 KiB that holds certificates.
pub fn ca_pem(s: &str) -> Result<&str, &'static str> {
    if s.len() > CA_MAX {
        return Err("CA certificate is larger than 64 KiB.");
    }
    tls_config(Some(s.as_bytes())).map_err(|_| "CA certificate is not valid PEM.")?;
    Ok(s)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        for ok in
            ["news.example.com", "news-1.example.com.", "10.0.0.5", "::1", "2001:db8::1", "localhost", "a_b.example"]
        {
            assert!(host(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            " ",
            "https://news.example.com",
            "news.example.com:563",
            "news.example.com/x",
            "user@news.example.com",
            "-a.example",
            "a-.example",
            "a..example",
            "999.1.1.1",
            "exa mple.com",
            "ex\u{e4}mple.com",
            &"a".repeat(64),
            &format!("{}.com", "a.".repeat(130)),
        ] {
            assert!(host(bad).is_err(), "{bad}");
        }
        assert_eq!(host("  news.example.com  ").unwrap(), "news.example.com");
    }

    #[test]
    fn numbers() {
        assert_eq!(port(563).unwrap(), 563);
        for bad in [0, -1, 65536, i64::MAX] {
            assert!(port(bad).is_err());
        }
        assert!(connections(1).is_ok() && connections(100).is_ok());
        assert!(connections(0).is_err() && connections(101).is_err());
        assert!(pipeline_depth(4).is_ok() && pipeline_depth(5).is_err() && pipeline_depth(0).is_err());
        assert!(priority(0).is_ok() && priority(1).is_ok() && priority(2).is_err());
    }

    #[test]
    fn names_and_credentials() {
        assert_eq!(name("  Main  ").unwrap(), "Main");
        for bad in ["", "   ", "a\nb", &"x".repeat(65)] {
            assert!(name(bad).is_err());
        }
        assert!(credential(" pass with spaces ", "password").is_ok());
        for bad in ["", "a\r\nQUIT", "a\0b", &"x".repeat(257)] {
            assert!(credential(bad, "user").is_err());
        }
        assert!(credential(&"x".repeat(256), "user").is_ok());
    }

    #[test]
    fn ca() {
        let (cert, _) = crate::tls::generate(&["x.test".to_owned()]).unwrap();
        assert!(ca_pem(&cert).is_ok());
        assert!(ca_pem("not pem").is_err());
        assert!(ca_pem(&"a".repeat(CA_MAX + 1)).is_err());
    }
}
