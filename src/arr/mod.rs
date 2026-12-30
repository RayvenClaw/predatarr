//! Access to the APIs of Radarr, Sonarr and the apps that grew out of them (SPEC §3, §7.6).

pub mod client;
pub mod models;
pub mod retry;
pub mod works;

pub use client::{
    ArrClient, ArrError, ArrKind, HttpClient, MainKind, RemoveOptions, validate_base_url, validate_proxy_url,
};
