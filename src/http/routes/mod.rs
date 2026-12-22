pub mod ai;
pub mod ai_streams;
pub mod auth;
pub mod backup;
pub mod bazarr;
pub mod cast;
pub mod clients;
pub mod collections;
pub mod compliance;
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
pub mod kept_nzb;
pub mod keys;
pub mod library;
pub mod logs;
pub mod lookup;
pub mod media_servers;
pub mod moments;
pub mod notify;
pub mod nzb_check;
pub mod nzb_library;
pub mod nzb_offline;
pub mod nzb_replace;
pub mod nzb_suggest;
pub mod outcomes;
pub mod overrides;
pub mod passkeys;
pub mod positions;
pub mod propers;
pub mod prowlarr;
pub mod proxies;
pub mod queue;
pub mod queue_client;
pub mod reference;
pub mod retention;
pub mod search;
pub mod search_images;
pub mod sendto;
pub mod storage;
pub mod stream;
pub mod stream_another;
pub mod stream_files;
pub mod stream_own;
pub mod stream_status;
pub mod stream_subs;
pub mod stuck;
pub mod system;
pub mod target_presets;
pub mod targets;
pub mod titles;
pub mod torznab;
pub mod transfer;
pub mod transfer_settings;
pub mod two_factor;
pub mod usenet;
pub mod users;
pub mod views;
pub mod webhook;

/// A write's result, with a UNIQUE violation answered as `clash`: a save that raced the name check
/// before it (two tabs, a double submit) is a name taken, not a 500. Only for tables whose one
/// UNIQUE constraint is the name.
pub(crate) fn name_clash<T>(
    r: Result<T, sqlx::Error>,
    clash: impl FnOnce() -> crate::http::ApiError,
) -> Result<T, crate::http::ApiError> {
    match r {
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(clash()),
        r => Ok(r?),
    }
}

/// Path ids are positive SQLite rowids; anything else can't exist.
pub(crate) fn valid_id(id: i64) -> Result<i64, crate::http::ApiError> {
    if id > 0 { Ok(id) } else { Err(crate::http::ApiError::NOT_FOUND) }
}
