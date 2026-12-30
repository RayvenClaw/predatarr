//! predatarr: language-aware Radarr/Sonarr hunting. See `docs/SPEC.md`.
#![forbid(unsafe_code)]

pub mod accounts;
pub mod arr;
pub mod arrcfg;
pub mod backup;
pub mod bazarr;
pub mod codec;
pub mod config;
pub mod date;
pub mod db;
pub mod detach;
pub mod discover;
pub mod dub;
pub mod filter;
pub mod hash;
pub mod hex;
pub mod http;
pub mod hunt;
pub mod indexers;
pub mod lang;
pub mod listener;
pub mod logger;
pub mod logs;
pub mod media;
pub mod mediaserver;
pub mod notify;
pub mod offline;
pub mod panics;
pub mod proxy;
pub mod qr;
pub mod queue;
pub mod rekey;
pub mod remux;
pub mod retention;
pub mod rules;
pub mod runs;
pub mod secrets;
pub mod sendto;
pub mod settings;
pub mod storage;
pub mod stream;
pub mod suggest;
pub mod sysmon;
#[doc(hidden)]
pub mod testutil;
pub mod time_zone;
pub mod titles;
pub mod tls;
pub mod totp;
pub mod tty;
pub mod updates;
pub mod usenet;
pub mod users;
pub mod version;
pub mod vfs;
pub mod vpn;
pub mod webauthn;
pub mod webhook;
pub mod x509;
pub mod xchacha;

/// The error of work whose failure is only logged or reported as a 500. `?` converts any error
/// type, and a `String` or `&str` message, into it.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Current time as Unix seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
