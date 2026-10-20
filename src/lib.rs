//! predatarr: language-aware Radarr/Sonarr hunting. See `docs/SPEC.md`.

pub mod arr;
pub mod bazarr;
pub mod config;
pub mod db;
pub mod discover;
pub mod http;
pub mod hunt;
pub mod indexers;
pub mod lang;
pub mod listener;
pub mod logs;
pub mod queue;
pub mod rules;
pub mod secrets;
pub mod settings;
pub mod titles;
pub mod tls;
pub mod users;

/// Current time as Unix seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
