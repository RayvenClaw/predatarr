//! The HTTP server: router, middleware stack, OpenAPI (SPEC §7.5, §8).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::header::{
    ACCEPT, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, LOCATION, SET_COOKIE,
};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use layers::{Gzip, gzip, header_if_absent, header_overriding};
use sqlx::SqlitePool;
use tokio::sync::watch;
use tower::ServiceExt;
use tracing::Instrument;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::openapi::{OpenApi as OpenApiDoc, SecurityRequirement};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::arr::HttpClient;
use crate::config::Config;
use crate::hunt::{Deps, Supervisor};
use crate::secrets::SecretKey;

pub mod auth;
pub mod counts;
pub mod dub_checks;
pub(crate) mod error;
mod files;
mod layers;
pub mod picture;
pub mod routes;
pub mod search_images;
pub mod search_store;
pub mod viewer;
mod web;

use error::ErrorInfo;
pub use error::{ApiError, ApiJson, ApiJsonOrDefault, ErrorBody, ErrorDetail};

pub const MAX_BODY_BYTES: usize = 64 * 1024;
/// A VPN config at its limit, as a JSON string: a form with it must reach the check that names it.
const PROXY_MAX_BYTES: usize = 2 * crate::vpn::CONFIG_MAX;
/// A configuration restore takes back a whole export: thousands of title aliases and hundreds of
/// indexers with their links don't fit in `MAX_BODY_BYTES`.
pub const RESTORE_MAX_BYTES: usize = 4 * 1024 * 1024;
/// A webhook call: a season pack's import lists every episode and file (arr-webhook.md §4).
pub const HOOK_MAX_BYTES: usize = 1024 * 1024;
/// Smaller answers fit one packet either way.
const COMPRESS_FROM: u64 = 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// A database snapshot copies and rewrites the whole file before its first byte goes out.
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(120);
const STREAM_RECHECK: Duration = Duration::from_secs(60);
/// The event stream's heartbeat; the client treats 45 s without an event as a dead stream.
const STREAM_PING: Duration = Duration::from_secs(15);
/// Plain http redirects a browser to https only for a `Host` (a DNS name is ≤ 253, plus a port)
/// and a target up to these lengths.
const MAX_HOST: usize = 260;
const MAX_LOCATION: usize = 4096;
/// `media-src` names `blob:` because the player feeds the video element from a MediaSource, whose URL is
/// a `blob:` one the page created itself (docs/specs/streaming.md §9.4). `style-src-elem` allows exactly one
/// inline stylesheet by its hash: the buffering spinner's keyframes, which the Video.js player injects.
const CSP: &str = "default-src 'self'; object-src 'none'; img-src 'self' data:; media-src 'self' blob:; style-src-elem 'self' 'sha256-20mtW7QL/m+GnGSlicaFajrhxQFmju52t2iGt9eIJ9A='; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub cfg: Arc<Config>,
    pub key: Arc<SecretKey>,
    /// Failed logins and password checks.
    pub throttle: Arc<auth::LoginThrottle>,
    /// Failed proxy-key, download-link and webhook checks: apart from `throttle`, so cheap
    /// unauthenticated requests can't fill the login lockout table.
    pub key_throttle: Arc<auth::LoginThrottle>,
    /// Writes a busy client is limited to once a period (key use, rejected proxy headers).
    pub recent: Arc<auth::Recent>,
    /// Verified against for unknown usernames, so timing doesn't reveal them.
    pub dummy_hash: Arc<str>,
    pub started: Instant,
    /// Outbound client for *arr requests.
    pub http: HttpClient,
    /// Per-instance sync workers.
    pub hunt: Arc<Supervisor>,
    /// Upcoming-anime discovery (docs/specs/anime-discovery.md).
    pub discover: Arc<crate::discover::Discovery>,
    /// The indexer proxy and its cache (docs/specs/indexer-proxy.md).
    /// The library counts, kept until the library changes.
    pub counts: Arc<counts::Counts>,
    pub indexers: Arc<crate::indexers::Indexers>,
    /// The film series every Radarr last listed (docs/specs/film-series.md).
    pub collections: Arc<routes::collections::Cache>,
    /// Local language titles (docs/specs/language-titles.md).
    pub titles: Arc<crate::titles::Titles>,
    /// The release filter (docs/specs/release-filter.md).
    pub filter: Arc<crate::filter::Filter>,
    /// What the proxy noticed about dubs (docs/specs/dub-availability.md).
    pub dubs: Arc<crate::dub::Dubs>,
    /// The *arr's webhook (docs/specs/arr-webhook.md).
    pub webhooks: Arc<crate::webhook::Webhooks>,
    /// Cover images of the library browser (docs/specs/library-browser.md).
    pub images: Arc<crate::media::images::Images>,
    /// Streaming sessions (docs/specs/streaming.md).
    pub streams: Arc<crate::stream::hub::Hub>,
    /// Manual searches in memory (docs/specs/indexer-proxy.md §8.7).
    pub searches: Arc<search_store::SearchStore>,
    /// Pictures of found releases, downloaded on request (docs/specs/indexer-proxy.md §8.8).
    pub search_images: Arc<search_images::SearchImages>,
    /// The library's offline copies, and the call that wakes their download.
    pub offline: Arc<crate::offline::Store>,
    pub offline_wake: Arc<tokio::sync::Notify>,
    /// The check for new versions, and what is new in this one (docs/specs/updates.md).
    pub updates: Arc<crate::updates::Updates>,
    /// Live plain-http connections on the shared port (see `listener`).
    pub plain_conns: Arc<crate::listener::PlainConns>,
    /// How often an open event stream re-checks the credentials it was opened with.
    pub stream_recheck: Duration,
    /// How often an open event stream sends a `ping`, whatever else it sends.
    pub stream_ping: Duration,
    /// Turns true once, on shutdown: long-lived responses (the event streams) end on it.
    shutting_down: watch::Sender<bool>,
    setup_done: Arc<AtomicBool>,
}

/// How long a read waits for the counters in memory to be written out ([`AppState::flush_indexers_for_read`]).
const READ_FLUSH_WAIT: Duration = Duration::from_secs(1);

impl AppState {
    /// Builds the state; hashes the dummy password, so call it off the async path.
    pub fn new(db: SqlitePool, cfg: Config, key: SecretKey, http: HttpClient) -> Self {
        let key = Arc::new(key);
        let deps = Deps { db: db.clone(), key: key.clone(), http: http.clone() };
        let hunt = Supervisor::new(deps.clone());
        let discover = crate::discover::Discovery::new(deps.clone(), cfg.data_dir.clone());
        discover.set_contact(cfg.contact.as_deref());
        let images = crate::media::images::Images::new(deps, &cfg.data_dir);
        let indexers = crate::indexers::Indexers::new(db.clone(), key.clone(), http.clone());
        let titles = crate::titles::Titles::new(db.clone(), http.clone(), cfg.contact.clone());
        let filter = crate::filter::Filter::new(db.clone());
        let dubs = crate::dub::Dubs::new(db.clone());
        let webhooks = crate::webhook::Webhooks::new(db.clone(), key.clone(), http.clone());
        let counts = Arc::new(counts::Counts::new(hunt.events.subscribe()));
        let streams = crate::stream::hub::Hub::new(Default::default(), Default::default());
        streams.set_store(db.clone());
        let offline = crate::offline::Store::new(cfg.offline_dir.clone(), key.clone());
        streams.set_local(offline.clone());
        let search_images = search_images::SearchImages::new(&cfg.data_dir);
        let updates = crate::updates::Updates::new(db.clone(), http.clone());
        Self {
            db,
            cfg: Arc::new(cfg),
            key,
            http,
            hunt,
            discover,
            indexers,
            counts,
            collections: Arc::default(),
            titles,
            filter,
            dubs,
            webhooks,
            images,
            streams,
            searches: search_store::SearchStore::new(),
            search_images,
            offline,
            offline_wake: Arc::default(),
            updates,
            plain_conns: Arc::default(),
            throttle: Arc::default(),
            key_throttle: Arc::default(),
            recent: Arc::default(),
            dummy_hash: crate::users::dummy_hash().into(),
            started: Instant::now(),
            stream_recheck: STREAM_RECHECK,
            stream_ping: STREAM_PING,
            shutting_down: watch::channel(false).0,
            setup_done: Arc::default(),
        }
    }

    /// Write the indexer counters held in memory out before a read shows them, waiting for that
    /// at most [`READ_FLUSH_WAIT`]. The background flush runs every two seconds anyway; this only
    /// makes a page current. Awaited inline, a read waited for the write lock as long as a sync, a
    /// hunt or a VM backup's filesystem freeze held it: up to the 20 s busy timeout. The flush runs
    /// on as its own task, so nothing it took out of memory is lost when the read goes on without it.
    pub async fn flush_indexers_for_read(&self) {
        let indexers = self.indexers.clone();
        let task = tokio::spawn(async move { indexers.flush().await });
        if tokio::time::timeout(READ_FLUSH_WAIT, task).await.is_err() {
            tracing::debug!("the indexer counters are still being written; the answer may lag them");
        }
    }

    /// [`Self::flush_indexers_for_read`] for the title counters and rename log.
    pub async fn flush_titles_for_read(&self) {
        let titles = self.titles.clone();
        let task = tokio::spawn(async move { titles.flush().await });
        if tokio::time::timeout(READ_FLUSH_WAIT, task).await.is_err() {
            tracing::debug!("the title counters are still being written; the answer may lag them");
        }
    }

    /// Ends every event stream, so a graceful shutdown doesn't wait for open GUI tabs.
    pub fn shutdown(&self) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let hub = self.streams.clone();
            hub.sessions().stop_all("shutdown");
            rt.spawn(async move { hub.drop_connections().await });
        }
        self.shutting_down.send_replace(true);
    }

    /// The last thing before the process exits, once the server has stopped: write out what the
    /// indexer, title and filter counters hold in memory (up to two seconds' worth, lost on every
    /// restart before), then close the database so its WAL is checkpointed.
    pub async fn finish(&self) {
        self.indexers.flush().await;
        self.titles.flush().await;
        self.filter.flush().await;
        self.dubs.flush().await;
        self.db.close().await;
    }

    /// Changes to true when `shutdown` is called.
    pub fn on_shutdown(&self) -> watch::Receiver<bool> {
        self.shutting_down.subscribe()
    }

    /// True once at least one user exists. Users can't be deleted, so it latches.
    pub async fn setup_done(&self) -> Result<bool, sqlx::Error> {
        if self.setup_done.load(Ordering::Relaxed) {
            return Ok(true);
        }
        let done = crate::db::auth::count_users(&self.db).await? > 0;
        if done {
            self.setup_done.store(true, Ordering::Relaxed);
        }
        Ok(done)
    }
}

#[derive(OpenApi)]
#[openapi(
    info(title = "predatarr", description = "Language-aware hunting for Radarr and Sonarr."),
    modifiers(&SecurityAddon),
    components(schemas(ErrorBody, ErrorDetail)),
)]
struct ApiDoc;

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, doc: &mut OpenApiDoc) {
        let components = doc.components.get_or_insert_with(Default::default);
        components
            .add_security_scheme("api_key", SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new("X-Api-Key"))));
        components.add_security_scheme(
            "session",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(auth::SESSION_COOKIE))),
        );
        // Every operation requires one of the two unless it says `security(())`.
        doc.security = Some(vec![
            SecurityRequirement::new("api_key", Vec::<String>::new()),
            SecurityRequirement::new("session", Vec::<String>::new()),
        ]);
    }
}

/// Public routes, protected routes, and the merged OpenAPI document.
fn api_parts() -> (Router<AppState>, Router<AppState>, OpenApiDoc) {
    let (public, public_doc) = OpenApiRouter::new()
        .routes(routes!(routes::auth::login))
        .routes(routes!(routes::two_factor::login_code))
        .routes(routes!(routes::passkeys::passkey_login_options))
        .routes(routes!(routes::passkeys::passkey_login))
        .routes(routes!(routes::system::health))
        .routes(routes!(routes::system::ready))
        .split_for_parts();
    let (protected, protected_doc) = OpenApiRouter::new()
        .routes(routes!(routes::auth::logout))
        .routes(routes!(routes::auth::me))
        .routes(routes!(routes::auth::change_password))
        .routes(routes!(routes::two_factor::two_factor_status))
        .routes(routes!(routes::two_factor::two_factor_setup))
        .routes(routes!(routes::two_factor::two_factor_enable))
        .routes(routes!(routes::two_factor::two_factor_disable))
        .routes(routes!(routes::two_factor::two_factor_recovery_codes))
        .routes(routes!(routes::passkeys::list_passkeys))
        .routes(routes!(routes::passkeys::passkey_register_options))
        .routes(routes!(routes::passkeys::passkey_register))
        .routes(routes!(routes::passkeys::rename_passkey, routes::passkeys::delete_passkey))
        .routes(routes!(routes::system::status))
        .routes(routes!(routes::system::storage))
        .routes(routes!(routes::system::problems))
        .routes(routes!(routes::logs::download))
        .routes(routes!(routes::logs::stored))
        .routes(routes!(routes::logs::get_level, routes::logs::put_level))
        .routes(routes!(routes::system::run_integrity))
        .routes(routes!(routes::system::run_job))
        .routes(routes!(routes::system::certificate))
        .routes(routes!(routes::system::certificate_download))
        .routes(routes!(routes::updates::get_updates, routes::updates::put_updates))
        .routes(routes!(routes::updates::check_updates))
        .routes(routes!(routes::updates::update_notes))
        .routes(routes!(routes::updates::updates_seen))
        .routes(routes!(routes::retention::get_retention, routes::retention::put_retention))
        .routes(routes!(routes::keys::list_api_keys, routes::keys::create_api_key))
        .routes(routes!(routes::keys::delete_api_key))
        .routes(routes!(routes::keys::list_ai_keys, routes::keys::create_ai_key))
        .routes(routes!(routes::keys::delete_ai_key))
        .routes(routes!(routes::keys::list_sessions))
        .routes(routes!(routes::keys::delete_session))
        .routes(routes!(routes::keys::revoke_other_sessions))
        .routes(routes!(routes::users::list_users, routes::users::create_user))
        .routes(routes!(routes::users::update_user, routes::users::delete_user))
        .routes(routes!(routes::users::reset_user_two_factor))
        .routes(routes!(routes::passkeys::reset_user_passkeys))
        .routes(routes!(routes::instances::list_instances, routes::instances::create_instance))
        .routes(routes!(
            routes::instances::get_instance,
            routes::instances::update_instance,
            routes::instances::delete_instance
        ))
        .routes(routes!(routes::instances::test_draft))
        .routes(routes!(routes::instances::test_instance))
        .routes(routes!(routes::filter::filter_report))
        .routes(routes!(routes::filter::filter_rules))
        .routes(routes!(routes::filter::filter_explain))
        .routes(routes!(routes::filter::filter_diagnostics))
        .routes(routes!(routes::instances::sync_instance))
        .routes(routes!(routes::instances::hunt_instance))
        .routes(routes!(routes::instances::reset_exhausted))
        .routes(routes!(routes::instances::accept_library))
        .routes(routes!(routes::instances::pause_instance))
        .routes(routes!(routes::instances::resume_instance))
        .routes(routes!(routes::instances::detach_preview, routes::instances::detach_instance))
        .routes(routes!(routes::queue_client::get_queue_client, routes::queue_client::put_queue_client))
        .routes(routes!(routes::instances::instance_tags))
        .routes(routes!(routes::instances::instance_preflight))
        .routes(routes!(routes::health::instance_health))
        .routes(routes!(routes::formats::get_formats))
        .routes(routes!(routes::formats::apply_formats))
        .routes(routes!(routes::formats::remove_formats))
        .routes(routes!(routes::extra_files::get_extra_files))
        .routes(routes!(routes::extra_files::fix_extra_files))
        .routes(routes!(routes::extra_files::undo_extra_files))
        .routes(routes!(routes::propers::get_propers))
        .routes(routes!(routes::propers::fix_propers))
        .routes(routes!(routes::propers::undo_propers))
        .routes(routes!(routes::delay::get_delay))
        .routes(routes!(routes::delay::apply_delay))
        .routes(routes!(routes::delay::remove_delay))
        .routes(routes!(routes::bazarr::get_bazarr, routes::bazarr::put_bazarr, routes::bazarr::delete_bazarr))
        .routes(routes!(routes::bazarr::test_bazarr))
        .routes(routes!(routes::instances::get_assignments, routes::instances::put_assignments))
        .routes(routes!(routes::indexers::list_indexers, routes::indexers::create_indexer))
        .routes(routes!(
            routes::indexers::get_indexer,
            routes::indexers::update_indexer,
            routes::indexers::delete_indexer
        ))
        .routes(routes!(routes::indexers::test_indexer))
        .routes(routes!(routes::indexers::reset_learned_limit))
        .routes(routes!(routes::indexers::bulk_indexers))
        .routes(routes!(routes::clients::list_clients, routes::clients::create_client))
        .routes(routes!(routes::clients::update_client, routes::clients::delete_client))
        .routes(routes!(routes::clients::rotate_client))
        .routes(routes!(routes::proxies::list_proxies, routes::proxies::create_proxy))
        .routes(routes!(routes::proxies::update_proxy, routes::proxies::delete_proxy))
        .routes(routes!(routes::proxies::test_proxy))
        .routes(routes!(routes::notify::list_channels, routes::notify::create_channel))
        .routes(routes!(routes::notify::update_channel, routes::notify::delete_channel))
        .routes(routes!(routes::notify::test_channel))
        .routes(routes!(routes::media_servers::list_servers, routes::media_servers::create_server))
        .routes(routes!(routes::media_servers::update_server, routes::media_servers::delete_server))
        .routes(routes!(routes::media_servers::test_server))
        .routes(routes!(routes::usenet::list_providers, routes::usenet::create_provider))
        .routes(routes!(routes::usenet::update_provider, routes::usenet::delete_provider))
        .routes(routes!(routes::usenet::set_quota))
        .routes(routes!(routes::usenet::test_provider))
        .routes(routes!(routes::stream_status::usenet_status))
        .routes(routes!(routes::usenet::get_settings, routes::usenet::patch_settings))
        .routes(routes!(routes::cast::create_cast))
        .routes(routes!(routes::stream::get_stream, routes::stream::stop_stream))
        .routes(routes!(routes::stream::detach_stream))
        .routes(routes!(routes::stream::master_playlist))
        .routes(routes!(routes::stream::media_playlist))
        .routes(routes!(routes::stream::init_segment))
        .routes(routes!(routes::stream::media_segment))
        .routes(routes!(routes::stream::seek_preview))
        .routes(routes!(routes::stream::subtitles))
        .routes(routes!(routes::stream::image_subtitles))
        .routes(routes!(routes::positions::get_position, routes::positions::put_position))
        .routes(routes!(routes::moments::list_moments))
        .routes(routes!(routes::moments::get_moment, routes::moments::update_moment, routes::moments::delete_moment))
        .routes(routes!(routes::moments::stream_moments, routes::moments::add_moment))
        .routes(routes!(routes::positions::library_progress))
        .routes(routes!(routes::positions::continue_watching))
        .routes(routes!(routes::positions::set_entry_watched))
        .routes(routes!(routes::stream::download_video))
        .routes(routes!(routes::stream::unlock_stream))
        .routes(routes!(routes::stream_subs::upload))
        .routes(routes!(routes::stream_subs::saved))
        .routes(routes!(routes::stream_subs::forget))
        .routes(routes!(routes::stream_files::list_files))
        .routes(routes!(routes::stream_files::play_file))
        .routes(routes!(routes::stream_files::browse_files))
        .routes(routes!(routes::stream_files::download_file))
        .routes(routes!(routes::stream_files::file_image))
        .routes(routes!(routes::stream_files::file_epub))
        .routes(routes!(routes::stream_files::file_epub_chapter))
        .routes(routes!(routes::stream_files::file_epub_resource))
        .routes(routes!(routes::nzb_library::list_saved_nzbs, routes::nzb_add::add_found_nzb))
        .routes(routes!(routes::nzb_add::add_own_nzb))
        .routes(routes!(routes::nzb_library::rename_saved_nzb, routes::nzb_library::delete_saved_nzb))
        .routes(routes!(routes::nzb_library::download_saved_nzb))
        .routes(routes!(routes::nzb_library::stream_saved_nzb))
        .routes(routes!(routes::nzb_offline::keep_offline, routes::nzb_offline::remove_offline))
        .routes(routes!(routes::kept_nzb::list_kept_nzbs))
        .routes(routes!(routes::kept_nzb::download_kept_nzb))
        .routes(routes!(routes::kept_nzb::save_kept_nzb))
        .routes(routes!(routes::nzb_replace::replacement_search))
        .routes(routes!(routes::nzb_replace::replacements))
        .routes(routes!(routes::nzb_replace::replace_nzb))
        .routes(routes!(routes::nzb_check::check_saved_nzb))
        .routes(routes!(routes::nzb_suggest::suggest_nzb_names))
        .routes(routes!(routes::nzb_suggest::apply_nzb_suggestions))
        .routes(routes!(routes::sendto::send_saved_nzb))
        .routes(routes!(routes::sendto::send_found_release))
        .routes(routes!(routes::sendto::send_targets))
        .routes(routes!(routes::sendto::list_download_clients, routes::sendto::create_download_client))
        .routes(routes!(routes::sendto::update_download_client, routes::sendto::delete_download_client))
        .routes(routes!(routes::sendto::test_download_client))
        .routes(routes!(routes::nzb_library::move_saved_nzb))
        .routes(routes!(routes::nzb_library::move_many_nzbs))
        .routes(routes!(routes::nzb_library::delete_many_nzbs))
        .routes(routes!(routes::nzb_library::list_nzb_folders, routes::nzb_library::create_nzb_folder))
        .routes(routes!(routes::nzb_library::rename_nzb_folder, routes::nzb_library::delete_nzb_folder))
        .routes(routes!(routes::nzb_library::move_nzb_folder))
        .routes(routes!(routes::nzb_library::set_nzb_folder_icon, routes::nzb_library::clear_nzb_folder_icon))
        .routes(routes!(routes::nzb_library::get_nzb_folder_image, routes::nzb_library::set_nzb_folder_image))
        .routes(routes!(
            routes::nzb_library::get_nzb_poster,
            routes::nzb_library::set_nzb_poster,
            routes::nzb_library::clear_nzb_poster
        ))
        .routes(routes!(routes::prowlarr::inventory))
        .routes(routes!(routes::indexers::indexer_usage))
        .routes(routes!(routes::indexers::indexer_stats))
        .routes(routes!(routes::indexers::indexer_answers))
        .routes(routes!(routes::indexers::indexer_overlap))
        .routes(routes!(routes::indexers::indexer_requests))
        .routes(routes!(routes::indexers::arr_request))
        .routes(routes!(routes::indexers::list_links))
        .routes(routes!(routes::indexers::put_link, routes::indexers::delete_link))
        .routes(routes!(
            routes::indexers::get_sync_settings,
            routes::indexers::put_sync_settings,
            routes::indexers::run_sync
        ))
        .routes(routes!(routes::indexers::sync_preview))
        .routes(routes!(routes::webhook::get_webhook, routes::webhook::put_webhook))
        .routes(routes!(routes::webhook::webhook_preview))
        .routes(routes!(routes::webhook::sync_webhook))
        .routes(routes!(routes::webhook::rotate_webhook))
        .routes(routes!(routes::indexers::proxy_key_status))
        .routes(routes!(routes::indexers::rotate_proxy_key))
        .routes(routes!(routes::indexers::cache_stats))
        .routes(routes!(routes::indexers::purge_cache))
        .routes(routes!(routes::indexers::put_cache_settings))
        .routes(routes!(routes::search::manual_search))
        .routes(routes!(routes::search::search_status, routes::search::search_cancel))
        .routes(routes!(routes::search::search_releases))
        .routes(routes!(routes::search::search_stop))
        .routes(routes!(routes::search::manual_download))
        .routes(routes!(routes::search_images::load_images))
        .routes(routes!(routes::search_images::image_state))
        .routes(routes!(routes::search_images::search_image))
        .routes(routes!(routes::titles::list_titles))
        .routes(routes!(routes::titles::title_sources))
        .routes(routes!(routes::titles::title_languages))
        .routes(routes!(routes::titles::title_stats))
        .routes(routes!(routes::group_blocks::list_group_blocks))
        .routes(routes!(routes::group_blocks::delete_group_block))
        .routes(routes!(routes::titles::title_yield))
        .routes(routes!(routes::titles::put_title_yield_settings))
        .routes(routes!(routes::titles::title_renames))
        .routes(routes!(routes::titles::match_release))
        .routes(routes!(routes::titles::refresh_titles))
        .routes(routes!(routes::titles::get_title))
        .routes(routes!(routes::titles::add_alias))
        .routes(routes!(routes::titles::remove_alias))
        .routes(routes!(routes::targets::list_targets, routes::targets::create_target))
        .routes(routes!(routes::targets::get_target, routes::targets::update_target, routes::targets::delete_target))
        .routes(routes!(routes::targets::preview_target))
        .routes(routes!(routes::target_presets::export_targets))
        .routes(routes!(routes::target_presets::import_targets))
        .routes(routes!(routes::targets::languages))
        .routes(routes!(routes::items::list_items))
        .routes(routes!(routes::items::item_facets))
        .routes(routes!(routes::items::item_qualities))
        .routes(routes!(routes::items::get_item))
        .routes(routes!(routes::items::item_poster))
        .routes(routes!(routes::items::release_check))
        .routes(routes!(routes::items::take_release))
        .routes(routes!(routes::items::item_actions))
        .routes(routes!(routes::items::group_hunt))
        .routes(routes!(routes::items::release_checks))
        .routes(routes!(routes::overrides::put_original_language))
        .routes(routes!(routes::overrides::put_title_original_language))
        .routes(routes!(routes::overrides::put_audio_language))
        .routes(routes!(routes::overrides::put_waiver, routes::overrides::delete_waiver))
        .routes(routes!(routes::overrides::put_series_ignore, routes::overrides::delete_series_ignore))
        .routes(routes!(routes::overrides::list_series_ignores))
        .routes(routes!(routes::items::stats))
        .routes(routes!(routes::dubs::get_dubs, routes::dubs::put_dubs))
        .routes(routes!(routes::library::list_library))
        .routes(routes!(routes::library::library_facets))
        .routes(routes!(routes::library::library_formats))
        .routes(routes!(routes::storage::library_storage))
        .routes(routes!(routes::library::get_library_title))
        .routes(routes!(routes::library::library_image))
        .routes(routes!(routes::library::refresh_library_title))
        .routes(routes!(routes::history::history))
        .routes(routes!(routes::compliance::compliance))
        .routes(routes!(routes::outcomes::outcomes))
        .routes(routes!(routes::forecast::forecast))
        .routes(routes!(routes::stuck::stuck))
        .routes(routes!(routes::views::list_views, routes::views::create_view))
        .routes(routes!(routes::views::update_view, routes::views::delete_view))
        .routes(routes!(routes::keys::list_audit))
        .routes(routes!(routes::backup::export_config, routes::backup::restore_config))
        .routes(routes!(routes::backup::download_database))
        .routes(routes!(routes::backup::get_schedule, routes::backup::put_schedule))
        .routes(routes!(routes::backup::take_snapshot))
        .routes(routes!(routes::backup::download_snapshot, routes::backup::delete_snapshot))
        .routes(routes!(routes::queue::list_actions))
        .routes(routes!(routes::queue::pending))
        .routes(routes!(routes::queue::approve_action))
        .routes(routes!(routes::queue::dismiss_action))
        .routes(routes!(routes::queue::undismiss_action))
        .routes(routes!(routes::queue::list_episode_offsets))
        .routes(routes!(routes::queue::delete_episode_offset))
        .routes(routes!(routes::queue::decide_entry))
        .routes(routes!(routes::queue::list_entries))
        .routes(routes!(routes::queue::list_quality_claims))
        .routes(routes!(routes::queue::quality_claims_summary))
        .routes(routes!(routes::queue::scan_queue))
        .routes(routes!(routes::hunts::list_hunts))
        .routes(routes!(routes::hunts::list_logs))
        .routes(routes!(routes::hunts::events))
        .routes(routes!(routes::discover::get_settings, routes::discover::patch_settings))
        .routes(routes!(routes::discover::status))
        .routes(routes!(routes::discover::run_now))
        .routes(routes!(routes::discover::list_rules, routes::discover::create_rule))
        .routes(routes!(routes::discover::get_rule, routes::discover::update_rule, routes::discover::delete_rule))
        .routes(routes!(routes::discover::preview_rule))
        .routes(routes!(routes::discover::sonarr_options))
        .routes(routes!(routes::discover::radarr_options))
        .routes(routes!(routes::discover::list_candidates))
        .routes(routes!(routes::discover::get_candidate))
        .routes(routes!(routes::discover::candidate_cover))
        .routes(routes!(routes::discover::tvdb_suggestions))
        .routes(routes!(routes::discover::tmdb_suggestions))
        .routes(routes!(routes::discover::actions))
        .routes(routes!(routes::lookup::lookup))
        .routes(routes!(routes::lookup::lookup_cover))
        .routes(routes!(routes::lookup::lookup_add))
        .routes(routes!(routes::lookup::lookup_search))
        .routes(routes!(routes::collections::collections))
        .split_for_parts();
    let mut doc = ApiDoc::openapi();
    doc.merge(public_doc);
    doc.merge(protected_doc);
    (public, protected, doc)
}

/// The OpenAPI document (`GET /api/v1/openapi.json`; the frontend types come from it).
pub fn openapi() -> OpenApiDoc {
    api_parts().2
}

/// The whole application. `web_dir` holds the built GUI, if any.
pub fn router(state: AppState, web_dir: Option<&Path>) -> Router {
    let (public, protected, doc) = api_parts();
    // Built once per process, not per router (tests build one each): the document is fixed for the
    // life of the process.
    static DOCS: OnceLock<(Arc<str>, Arc<str>)> = OnceLock::new();
    let (doc_json, reference_html) = DOCS
        .get_or_init(|| {
            let doc_json: Arc<str> = doc.to_json().expect("the OpenAPI document serializes").into();
            let reference_html: Arc<str> = serde_json::from_str::<serde_json::Value>(&doc_json)
                .map(|v| routes::reference::render(&v))
                .expect("the OpenAPI document is JSON")
                .into();
            (doc_json, reference_html)
        })
        .clone();

    // Deny by default: everything not explicitly public sits behind `require_auth`,
    // including the catch-all, so unknown /api paths answer 401 rather than 404.
    let protected = protected
        .route(
            "/api/v1/openapi.json",
            get(move || async move { ([(CONTENT_TYPE, "application/json")], doc_json.to_string()) }),
        )
        .route(
            "/api/v1/reference",
            get(move || async move { ([(CONTENT_TYPE, "text/html; charset=utf-8")], reference_html.to_string()) }),
        )
        .route(
            "/api/v1/reference.css",
            get(|| async { ([(CONTENT_TYPE, "text/css; charset=utf-8")], routes::reference::CSS) }),
        )
        .route("/api/{*rest}", any(|| async { ApiError::NOT_FOUND }))
        .layer(from_fn_with_state(state.clone(), auth::require_auth));

    // `/torznab` has its own credentials (a proxy key or a download token), never a session.
    let mut app = public
        .merge(routes::torznab::router())
        // `/cast` has its own credential too (a link made for one stream, docs/specs/streaming.md §27).
        .merge(routes::cast::router())
        // `/hooks` has its own credentials too (the instance's hook secret).
        .merge(routes::hooks::router())
        // `/api/v1/ai` has its own credentials too (an AI key), read-only.
        .merge(routes::ai::router(state.clone()))
        .merge(protected)
        .layer(from_fn_with_state(state.clone(), auth::csrf_guard))
        // API responses are never cached, unless a handler says otherwise (posters).
        .layer(header_if_absent(CACHE_CONTROL, HeaderValue::from_static("no-store")))
        // JSON lists shrink about tenfold, which phones on Wi-Fi or a VPN notice. Left out: small
        // answers, which gain nothing, images (posters) and the event stream, whose events must
        // not wait in a compressor's buffer; a database download keeps its length.
        .layer(from_fn_with_state(
            // Media segments are already compressed; gzip would only cost CPU.
            Gzip { min_size: COMPRESS_FROM, skip_types: &["application/octet-stream", "video/"] },
            gzip,
        ))
        .with_state(state.clone());

    if let Some(dir) = web_dir {
        match web::router(dir, &state.cfg.base_path) {
            Ok(web) => app = app.merge(web),
            Err(e) => tracing::warn!(error = %e, dir = %dir.display(), "web GUI not served"),
        }
    }

    let base = state.cfg.base_path.as_str();
    let app = if base == "/" {
        app
    } else {
        // `<base href>` is `{base}/`, so the page must answer there too, not only at `{base}`.
        let root = tower::ServiceBuilder::new()
            .map_request(|mut req: Request| {
                let query = req.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
                if let Ok(uri) = format!("/{query}").parse() {
                    *req.uri_mut() = uri;
                }
                req
            })
            .service(app.clone());
        Router::new().nest(base, app).route_service(&format!("{base}/"), root)
    };

    app.layer(header_overriding(HeaderName::from_static("content-security-policy"), HeaderValue::from_static(CSP)))
        .layer(header_overriding(
            HeaderName::from_static("x-content-type-options"),
            HeaderValue::from_static("nosniff"),
        ))
        .layer(header_overriding(HeaderName::from_static("referrer-policy"), HeaderValue::from_static("no-referrer")))
        // A site that opened the GUI in a new window keeps no handle to it, so it can't later point
        // that tab at a look-alike sign-in page. The GUI opens no window that needs its opener.
        .layer(header_overriding(
            HeaderName::from_static("cross-origin-opener-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        // No Strict-Transport-Security, on purpose (SPEC §8.2).
        .layer(from_fn_with_state(state.clone(), timeout_except_streams))
        .layer(from_fn_with_state(state.clone(), body_limit))
        .layer(from_fn_with_state(state.clone(), plain_guard))
        .layer(from_fn(catch_panics))
        .layer(from_fn(request_context))
}

/// Whether a request arrived over plain http on the shared port.
pub fn arrived_in_clear(st: &AppState, ext: &axum::http::Extensions) -> bool {
    ext.get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().is_some_and(|c| st.plain_conns.contains(&c.0))
}

/// Plain http on the shared port serves the indexer proxy and the liveness probe, nothing else:
/// no session, no API, no GUI ever travels in clear (docs/specs/indexer-proxy.md §9.4). A browser
/// that opened a GUI page over http is sent to the same page over https instead, unless it came
/// through a proxy; other clients get the JSON error, which says why.
async fn plain_guard(State(st): State<AppState>, req: Request, next: Next) -> Response {
    if arrived_in_clear(&st, req.extensions()) {
        let base = st.cfg.base_path.trim_end_matches('/');
        let path = req.uri().path();
        let proxy = path.strip_prefix(base).is_some_and(|p| p.starts_with("/torznab/")) && !path.contains("..");
        let health = matches!(path.strip_prefix(base), Some("/api/v1/health" | "/api/v1/ready"));
        // A TV or a player app that cannot trust our certificate: the cast link, if Settings allow
        // it. The handler checks that setting and the link; nothing else is served in clear.
        let cast = path.strip_prefix(base).is_some_and(|p| p.starts_with("/cast/")) && !path.contains("..");
        let safe = matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD);
        // The *arr's webhook calls, like its indexer calls, come in clear (arr-webhook.md §4).
        let hook = *req.method() == axum::http::Method::POST
            && path.strip_prefix(base).is_some_and(routes::hooks::is_hook_path);
        if !(hook || (safe && (proxy || health || cast))) {
            // A TLS-terminating proxy forwarding in clear would send the browser's https request
            // straight back here: a redirect loop. The error names the setting that fixes it. A
            // proxy that adds none of the usual headers (nginx's plain `proxy_pass`) still gives
            // itself away: the browser comes straight back with the marker of the very redirect it
            // would get again. A marker of a redirect to another host or page proves nothing, and
            // one of a redirect that never reached predatarr (a certificate warning the user backed
            // out of) runs out within seconds.
            let location = safe.then(|| https_location(&st, &req)).flatten().map(|l| (hop_tag(&l), l));
            let looped = location
                .as_ref()
                .is_some_and(|(tag, _)| cookie_values(req.headers(), HOP_COOKIE).any(|v| v == tag.as_str()));
            let proxied = via_proxy(&st, &req) || looped;
            if !proxied && let Some((tag, location)) = location {
                // Temporary: a cached permanent redirect would outlive switching TLS off.
                let headers = [
                    (LOCATION, location),
                    (CACHE_CONTROL, HeaderValue::from_static("no-store")),
                    (SET_COOKIE, hop_cookie(&st, &tag, HOP_MAX_AGE)),
                ];
                return (StatusCode::TEMPORARY_REDIRECT, headers).into_response();
            }
            let message = if proxied {
                "Use https for this. Behind a TLS proxy, set PREDATARR_TLS=off or proxy to https."
            } else {
                "Use https for this."
            };
            return ApiError::new(StatusCode::MISDIRECTED_REQUEST, "https_required", message).into_response();
        }
        return next.run(req).await;
    }
    // The redirect worked: drop its marker, so plain http redirects again the next time.
    let hop = cookie_values(req.headers(), HOP_COOKIE).next().is_some();
    let mut resp = next.run(req).await;
    if hop {
        resp.headers_mut().append(SET_COOKIE, hop_cookie(&st, "", 0));
    }
    resp
}

/// Set by the plain-http redirect to https, to the `hop_tag` of its `Location`. A plain-http
/// request that carries the tag of the redirect it would get came back through a proxy that
/// forwards in clear: redirecting again would loop.
const HOP_COOKIE: &str = "predatarr_https_hop";
/// Long enough to follow the redirect at once, short enough that a later visit is not taken for a
/// loop.
const HOP_MAX_AGE: i64 = 10;

/// The marker cookie (`max_age` 0 removes it). Not `Secure`: it is set over plain http, and holds
/// nothing secret.
fn hop_cookie(st: &AppState, tag: &str, max_age: i64) -> HeaderValue {
    let cookie = format!("{HOP_COOKIE}={tag}; HttpOnly; SameSite=Lax; Path={}; Max-Age={max_age}", st.cfg.base_path);
    // The base path is `^/[a-z0-9_/-]*$` (config.rs) and the tag is hex: always a valid header value.
    HeaderValue::from_str(&cookie).unwrap_or_else(|_| HeaderValue::from_static("predatarr_https_hop=; Max-Age=0"))
}

/// What the marker of a redirect to `location` holds: a short digest, so the cookie stays small
/// and carries none of the address.
fn hop_tag(location: &HeaderValue) -> String {
    crate::hex::encode(&crate::secrets::sha256(location.as_bytes())[..8])
}

/// The values of the cookies named `name` in the `Cookie` header(s).
fn cookie_values<'a>(headers: &'a axum::http::HeaderMap, name: &'a str) -> impl Iterator<Item = &'a str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(move |pair| pair.trim().split_once('=').filter(|(n, _)| *n == name).map(|(_, v)| v))
}

/// Headers a reverse proxy adds; one of them means the `Host` is not where the browser can reach
/// predatarr over https.
const PROXY_HEADERS: [&str; 6] =
    ["forwarded", "via", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-real-ip"];

/// Whether a request came through a reverse proxy: it carries a proxy's header, or the peer is
/// in `PREDATARR_TRUSTED_PROXIES`.
fn via_proxy(st: &AppState, req: &Request) -> bool {
    let peer = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| c.0.ip());
    PROXY_HEADERS.iter().any(|h| req.headers().contains_key(*h)) || peer.is_some_and(|ip| st.cfg.is_trusted_proxy(ip))
}

/// The https address of a GUI page a browser asked for directly over plain http (its `Accept`
/// names `text/html`): a path under the base path, outside `/api` and `/torznab`, on
/// `PREDATARR_PUBLIC_ORIGIN` or else the `Host` the browser used. `None` for any other request or
/// path, or a `Host` that is not a plain `host[:port]`.
fn https_location(st: &AppState, req: &Request) -> Option<HeaderValue> {
    let accept = req.headers().get(ACCEPT).map(HeaderValue::as_bytes).unwrap_or_default();
    if !accept.windows(9).any(|w| w.eq_ignore_ascii_case(b"text/html")) {
        return None;
    }
    let base = st.cfg.base_path.trim_end_matches('/');
    let rest = req.uri().path().strip_prefix(base)?;
    let under = |prefix: &str| rest.strip_prefix(prefix).is_some_and(|r| r.is_empty() || r.starts_with('/'));
    if !under("") || under("/api") || under("/torznab") {
        return None;
    }
    let origin = match &st.cfg.public_origin {
        Some(origin) => origin.clone(),
        None => {
            let host = req.headers().get(HOST)?.to_str().ok()?;
            let authority: axum::http::uri::Authority = host.parse().ok()?;
            if host.len() > MAX_HOST || authority.as_str().contains('@') {
                return None;
            }
            format!("https://{authority}")
        }
    };
    let location = format!("{origin}{}", req.uri().path_and_query().map_or("/", |p| p.as_str()));
    (location.len() <= MAX_LOCATION).then(|| HeaderValue::from_str(&location).ok()).flatten()
}

/// Every request body is capped before routing: at `MAX_BODY_BYTES`, `RESTORE_MAX_BYTES` for
/// `POST {base}/api/v1/backup/config`, `HOOK_MAX_BYTES` for a webhook call, or
/// `IMAGE_BODY_MAX_BYTES` for an NZB Library image. A longer `Content-Length` is refused unread, a longer
/// chunked body stops at the cap, and `Json`/`ApiJson` read no further either.
async fn body_limit(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let rest = req.uri().path().strip_prefix(st.cfg.base_path.trim_end_matches('/'));
    let post = req.method() == axum::http::Method::POST;
    let put = req.method() == axum::http::Method::PUT;
    let limit = match rest {
        Some("/api/v1/backup/config") if post => RESTORE_MAX_BYTES,
        Some(p) if post && routes::hooks::is_hook_path(p) => HOOK_MAX_BYTES,
        Some(routes::nzb_add::PATH) if post => routes::nzb_add::BODY_MAX_BYTES,
        Some(p) if post && routes::stream_subs::is_upload_path(p) => routes::stream_subs::BODY_MAX_BYTES,
        Some(p) if put && routes::nzb_library::is_image_path(p) => routes::nzb_library::IMAGE_BODY_MAX_BYTES,
        Some(p) if (post || put) && p.starts_with("/api/v1/proxies") => PROXY_MAX_BYTES,
        _ => MAX_BODY_BYTES,
    };
    // Refused unread when the client says it is too long; otherwise the body stops at the cap as it is read.
    let declared = req.headers().get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > limit as u64) {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let req = req.map(|body| Body::new(http_body_util::Limited::new(body, limit)));
    let limited = tower::ServiceBuilder::new().layer(DefaultBodyLimit::max(limit)).service(next);
    match limited.oneshot(req).await {
        Ok(resp) => resp.map(Body::new),
        Err(never) => match never {},
    }
}

/// A panic while answering fails only this request, with a generic 500 (`crate::panics`).
async fn catch_panics(req: Request, next: Next) -> Response {
    crate::panics::catch_async(next.run(req)).await.unwrap_or_else(|| error::ApiError::INTERNAL.into_response())
}

/// A 30 s limit on producing the response head, except for the SSE stream,
/// whose response legitimately stays open, and the database snapshot, which gets 2 min.
async fn timeout_except_streams(State(st): State<AppState>, req: Request, next: Next) -> Response {
    match time_limit(&st.cfg.base_path, req.uri().path()) {
        Some(limit) => within(limit, next.run(req)).await,
        None => next.run(req).await,
    }
}

/// Exact paths under the base path: any other path ending the same way gets the usual limit.
fn time_limit(base_path: &str, path: &str) -> Option<Duration> {
    match path.strip_prefix(base_path.trim_end_matches('/')) {
        Some("/api/v1/events") => None,
        Some("/api/v1/backup/database") => Some(SNAPSHOT_TIMEOUT),
        _ => Some(REQUEST_TIMEOUT),
    }
}

/// `resp`, or a 504 once `limit` passes (the handler is dropped where it stands). Not 408: that
/// one blames the client, and a browser resends the request on a reused connection, so a slow
/// POST would run twice.
async fn within(limit: Duration, resp: impl Future<Output = Response>) -> Response {
    tokio::time::timeout(limit, resp).await.unwrap_or_else(|_| ApiError::TIMEOUT.into_response())
}

/// Outermost layer: assigns a request id, logs the request (method, path,
/// status; never headers or query), and wraps every error in the envelope.
async fn request_context(mut req: Request, next: Next) -> Response {
    let request_id = crate::hex::encode(crate::secrets::random_bytes::<8>());
    // A client-supplied id would let callers forge log correlation.
    req.headers_mut().remove("x-request-id");
    let span = tracing::info_span!("request", request_id = %request_id, method = %req.method(), path = %loggable_path(req.uri().path()));
    let start = Instant::now();
    let resp = next.run(req).instrument(span.clone()).await;

    let status = resp.status();
    let raw = resp.extensions().get::<error::RawResponse>().is_some();
    let mut resp = if raw {
        resp
    } else if let Some(info) = resp.extensions().get::<ErrorInfo>().copied() {
        envelope(resp, info, &request_id)
    } else if status.is_client_error() || status.is_server_error() {
        let e = ApiError::for_status(status);
        envelope(resp, ErrorInfo { code: e.code, message: e.message }, &request_id)
    } else {
        resp
    };
    if let Ok(v) = HeaderValue::from_str(&request_id) {
        resp.headers_mut().insert("x-request-id", v);
    }
    span.in_scope(|| {
        let latency_ms = start.elapsed().as_millis() as u64;
        tracing::info!(target: crate::logs::ACCESS_TARGET, status = status.as_u16(), latency_ms, "request");
    });
    resp
}

/// Download tokens are bearer credentials: they never reach the log. The proxy's
/// (`/torznab/…/dl/<token>`) and manual search's (`/api/v1/search/download/<indexer>/<token>`)
/// are cut after the part before the token.
fn loggable_path(path: &str) -> std::borrow::Cow<'_, str> {
    const MANUAL: &str = "/api/v1/search/download/";
    // A cast link is its own credential: only the fixed start of its path is logged.
    if let Some(i) = path.find("/cast/") {
        return format!("{}…", &path[..i + "/cast/".len()]).into();
    }
    // The link a pushed release is fetched from is a credential too.
    if let Some(i) = path.find("/torznab/nzb/") {
        return format!("{}…", &path[..i + "/torznab/nzb/".len()]).into();
    }
    let proxy = path.find("/torznab/").and_then(|i| path[i..].find("/dl/").map(|j| i + j + 4));
    let manual = || path.find(MANUAL).map(|i| i + MANUAL.len());
    match proxy.or_else(manual) {
        Some(end) => format!("{}…", &path[..end]).into(),
        None => path.into(),
    }
}

fn envelope(resp: Response, info: ErrorInfo, request_id: &str) -> Response {
    let body = serde_json::json!({
        "error": { "code": info.code, "message": info.message, "request_id": request_id }
    });
    let (mut parts, _) = resp.into_parts();
    parts.extensions.remove::<ErrorInfo>();
    parts.headers.remove(CONTENT_LENGTH);
    // A framework rejection's text body may have been compressed on its way out; the envelope is not.
    parts.headers.remove(CONTENT_ENCODING);
    parts.headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Response::from_parts(parts, Body::from(body.to_string())).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_handler_past_the_limit_answers_504_not_408() {
        let slow = || async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            "late"
        };
        let app = Router::new()
            .route("/slow", get(slow))
            .layer(from_fn(|req: Request, next: Next| within(Duration::from_millis(20), next.run(req))))
            .layer(from_fn(request_context));
        let req = axum::http::Request::builder().uri("/slow").body(Body::empty()).unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::GATEWAY_TIMEOUT);
        let body: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "timeout");
    }

    #[tokio::test]
    async fn a_panicking_handler_answers_a_generic_500_and_the_router_keeps_serving() {
        let app = Router::new()
            .route("/boom", get(|| async { panic!("secret detail") as &str }))
            .route("/ok", get(|| async { "ok" }))
            .layer(from_fn(catch_panics))
            .layer(from_fn(request_context));
        let call = |uri| app.clone().oneshot(axum::http::Request::builder().uri(uri).body(Body::empty()).unwrap());
        let resp = call("/boom").await.unwrap();
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let raw = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(body["error"]["code"], "internal");
        assert!(!String::from_utf8_lossy(&raw).contains("secret detail"));
        assert_eq!(call("/ok").await.unwrap().status(), StatusCode::OK);
    }

    /// A rejection's text body gets gzipped, then replaced by the envelope: the envelope must not
    /// claim the gzip encoding it doesn't have.
    #[tokio::test]
    async fn an_error_envelope_over_a_compressed_rejection_is_not_marked_gzip() {
        #[derive(serde::Deserialize)]
        struct Q {
            #[allow(dead_code)]
            instance_id: i64,
        }
        let app = Router::new()
            .route("/q", get(|_: axum::extract::Query<Q>| async { "ok" }))
            .layer(from_fn_with_state(Gzip::DEFAULT, gzip))
            .layer(from_fn(request_context));
        let req =
            axum::http::Request::builder().uri("/q").header("accept-encoding", "gzip").body(Body::empty()).unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert!(resp.headers().get(CONTENT_ENCODING).is_none());
        let body: serde_json::Value =
            serde_json::from_slice(&axum::body::to_bytes(resp.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "invalid_request");
    }

    #[test]
    fn download_tokens_stay_out_of_the_access_log() {
        assert_eq!(loggable_path("/torznab/1/2/dl/secret"), "/torznab/1/2/dl/…");
        assert_eq!(loggable_path("/torznab/nzb/1/5-99-abcd"), "/torznab/nzb/…");
        assert_eq!(loggable_path("/pdr/api/v1/search/download/7/secret"), "/pdr/api/v1/search/download/…");
        assert_eq!(loggable_path("/api/v1/search"), "/api/v1/search");
        assert_eq!(loggable_path("/cast/s1/1793000000/abcd/seg/3.m4s"), "/cast/…");
        assert_eq!(loggable_path("/pdr/cast/s1/1/ab/master.m3u8"), "/pdr/cast/…");
    }

    #[test]
    fn the_database_snapshot_gets_longer_and_the_event_stream_no_limit() {
        assert_eq!(time_limit("/pdr", "/pdr/api/v1/backup/database"), Some(SNAPSHOT_TIMEOUT));
        assert_eq!(time_limit("/", "/api/v1/backup/config"), Some(REQUEST_TIMEOUT));
        assert_eq!(time_limit("/", "/api/v1/events"), None);
        assert_eq!(time_limit("/pdr/", "/pdr/api/v1/events"), None);
        // Only the exact paths: an unknown path that ends the same way still has a limit.
        assert_eq!(time_limit("/", "/x/api/v1/events"), Some(REQUEST_TIMEOUT));
        assert_eq!(time_limit("/pdr", "/api/v1/events"), Some(REQUEST_TIMEOUT));
        assert!(SNAPSHOT_TIMEOUT > REQUEST_TIMEOUT);
    }

    /// A request that waits out the database's write lock still answers before its own limit.
    #[test]
    fn a_request_outlasts_the_wait_for_the_write_lock() {
        assert!(crate::db::BUSY_TIMEOUT + Duration::from_secs(5) <= REQUEST_TIMEOUT);
    }
}
