//! Radarr/Sonarr API v3 access (SPEC §3, §7.6).

pub mod client;
pub mod models;
pub mod retry;

pub use client::{ArrClient, ArrError, ArrKind, HttpClient, RemoveOptions, validate_base_url, validate_proxy_url};
