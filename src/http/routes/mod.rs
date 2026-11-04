pub mod ai;
pub mod ai_streams;
pub mod auth;
pub mod backup;
pub mod bazarr;
pub mod cast;
pub mod clients;
pub mod delay;
pub mod discover;
pub mod dubs;
pub mod extra_files;
pub mod filter;
pub mod forecast;
pub mod formats;
pub mod group_blocks;
pub mod health;
pub mod history;
pub mod hooks;
pub mod hunts;
pub mod indexers;
pub mod instances;
pub mod items;
pub mod keys;
pub mod library;
pub mod logs;
pub mod notify;
pub mod nzb_check;
pub mod nzb_library;
pub mod outcomes;
pub mod overrides;
pub mod positions;
pub mod prowlarr;
pub mod proxies;
pub mod queue;
pub mod reference;
pub mod retention;
pub mod search;
pub mod stream;
pub mod stream_files;
pub mod stream_own;
pub mod stream_status;
pub mod stream_subs;
pub mod system;
pub mod targets;
pub mod titles;
pub mod torznab;
pub mod transfer;
pub mod transfer_settings;
pub mod two_factor;
pub mod usenet;
pub mod users;
pub mod webhook;

/// Path ids are positive SQLite rowids; anything else can't exist.
pub(crate) fn valid_id(id: i64) -> Result<i64, crate::http::ApiError> {
    if id > 0 { Ok(id) } else { Err(crate::http::ApiError::NOT_FOUND) }
}
