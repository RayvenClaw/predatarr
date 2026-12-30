//! Every integration test that shares one process, as one test binary.
//!
//! 122 separate binaries meant 122 links of a 200 MB executable each (about 26 GB of `target/`).
//! The files stay where they are and are included by path, so their `include_bytes!` paths and
//! their history are unchanged. Run one with `cargo test --test it <file>::`.
//!
//! Left out, each its own binary (see `[[test]]` in Cargo.toml): the ones that need a stack or the
//! network (`*_live`, `e2e*`), the release-mode benchmarks, and the ones that own process-wide
//! state (the panic hook, the global log subscriber and level, the process-wide problem list).

#[path = "../common/mod.rs"]
mod common;

#[path = "../account_expiry.rs"]
mod account_expiry;
#[path = "../accounts_api.rs"]
mod accounts_api;
#[path = "../ai_api.rs"]
mod ai_api;
#[path = "../api_sweep.rs"]
mod api_sweep;
#[path = "../arr_client.rs"]
mod arr_client;
#[path = "../audit_api.rs"]
mod audit_api;
#[path = "../backup_api.rs"]
mod backup_api;
#[path = "../bazarr_api.rs"]
mod bazarr_api;
#[path = "../bazarr_sonarr.rs"]
mod bazarr_sonarr;
#[path = "../cli.rs"]
mod cli;
#[path = "../client_keys.rs"]
mod client_keys;
#[path = "../collections_api.rs"]
mod collections_api;
#[path = "../compliance_api.rs"]
mod compliance_api;
#[path = "../config_export.rs"]
mod config_export;
#[path = "../config_export_more.rs"]
mod config_export_more;
#[path = "../date_corpus.rs"]
mod date_corpus;
#[path = "../db_memory.rs"]
mod db_memory;
#[path = "../db_storage.rs"]
mod db_storage;
#[path = "../db_writes.rs"]
mod db_writes;
#[path = "../delay_api.rs"]
mod delay_api;
#[path = "../detach.rs"]
mod detach;
#[path = "../discover.rs"]
mod discover;
#[path = "../discover_api.rs"]
mod discover_api;
#[path = "../discover_catalogs.rs"]
mod discover_catalogs;
#[path = "../discover_movies.rs"]
mod discover_movies;
#[path = "../discover_net.rs"]
mod discover_net;
#[path = "../dub_availability.rs"]
mod dub_availability;
#[path = "../extra_files_api.rs"]
mod extra_files_api;
#[path = "../filter_api.rs"]
mod filter_api;
#[path = "../filter_corpus.rs"]
mod filter_corpus;
#[path = "../filter_limits.rs"]
mod filter_limits;
#[path = "../filter_proxy.rs"]
mod filter_proxy;
#[path = "../forecast_api.rs"]
mod forecast_api;
#[path = "../formats_api.rs"]
mod formats_api;
#[path = "../grab_check.rs"]
mod grab_check;
#[path = "../grab_elsewhere.rs"]
mod grab_elsewhere;
#[path = "../grab_gate.rs"]
mod grab_gate;
#[path = "../history_api.rs"]
mod history_api;
#[path = "../http_security.rs"]
mod http_security;
#[path = "../hunt_groups.rs"]
mod hunt_groups;
#[path = "../hunt_order.rs"]
mod hunt_order;
#[path = "../hunt_policy.rs"]
mod hunt_policy;
#[path = "../indexer_answers.rs"]
mod indexer_answers;
#[path = "../indexer_api.rs"]
mod indexer_api;
#[path = "../indexer_budgets.rs"]
mod indexer_budgets;
#[path = "../indexer_bulk.rs"]
mod indexer_bulk;
#[path = "../indexer_combined.rs"]
mod indexer_combined;
#[path = "../indexer_identity.rs"]
mod indexer_identity;
#[path = "../indexer_limits.rs"]
mod indexer_limits;
#[path = "../indexer_magnets.rs"]
mod indexer_magnets;
#[path = "../indexer_manual_search.rs"]
mod indexer_manual_search;
#[path = "../indexer_multi.rs"]
mod indexer_multi;
#[path = "../indexer_overlap.rs"]
mod indexer_overlap;
#[path = "../indexer_prefetch.rs"]
mod indexer_prefetch;
#[path = "../indexer_proxy.rs"]
mod indexer_proxy;
#[path = "../indexer_requests.rs"]
mod indexer_requests;
#[path = "../indexer_stats.rs"]
mod indexer_stats;
#[path = "../indexer_sync.rs"]
mod indexer_sync;
#[path = "../instance_retry.rs"]
mod instance_retry;
#[path = "../library_api.rs"]
mod library_api;
#[path = "../library_ghosts.rs"]
mod library_ghosts;
#[path = "../lookup_api.rs"]
mod lookup_api;
#[path = "../media_servers.rs"]
mod media_servers;
#[path = "../migration_0120.rs"]
mod migration_0120;
#[path = "../migration_0142.rs"]
mod migration_0142;
#[path = "../more_apps.rs"]
mod more_apps;
#[path = "../notify_api.rs"]
mod notify_api;
#[path = "../nzb_library_api.rs"]
mod nzb_library_api;
#[path = "../nzb_suggest.rs"]
mod nzb_suggest;
#[path = "../openapi.rs"]
mod openapi;
#[path = "../openapi_ids.rs"]
mod openapi_ids;
#[path = "../origin_log.rs"]
mod origin_log;
#[path = "../outcomes_api.rs"]
mod outcomes_api;
#[path = "../passkeys.rs"]
mod passkeys;
#[path = "../positions_api.rs"]
mod positions_api;
#[path = "../propers_api.rs"]
mod propers_api;
#[path = "../proxies_api.rs"]
mod proxies_api;
#[path = "../proxy_listener.rs"]
mod proxy_listener;
#[path = "../queue.rs"]
mod queue;
#[path = "../queue_api.rs"]
mod queue_api;
#[path = "../queue_client.rs"]
mod queue_client;
#[path = "../reference_api.rs"]
mod reference_api;
#[path = "../rekey.rs"]
mod rekey;
#[path = "../relinfo_corpus.rs"]
mod relinfo_corpus;
#[path = "../reset_exhausted.rs"]
mod reset_exhausted;
#[path = "../retention.rs"]
mod retention;
#[path = "../runs.rs"]
mod runs;
#[path = "../schema_types.rs"]
mod schema_types;
#[path = "../search_images.rs"]
mod search_images;
#[path = "../send_to.rs"]
mod send_to;
#[path = "../server_lifetime.rs"]
mod server_lifetime;
#[path = "../snapshots.rs"]
mod snapshots;
#[path = "../sqlite_build.rs"]
mod sqlite_build;
#[path = "../storage_api.rs"]
mod storage_api;
#[path = "../stream_api.rs"]
mod stream_api;
#[path = "../stream_props.rs"]
mod stream_props;
#[path = "../stuck_api.rs"]
mod stuck_api;
#[path = "../sync.rs"]
mod sync;
#[path = "../target_presets.rs"]
mod target_presets;
#[path = "../titles_api.rs"]
mod titles_api;
#[path = "../titles_backup.rs"]
mod titles_backup;
#[path = "../titles_corpus.rs"]
mod titles_corpus;
#[path = "../titles_imdb.rs"]
mod titles_imdb;
#[path = "../titles_proxy.rs"]
mod titles_proxy;
#[path = "../titles_store.rs"]
mod titles_store;
#[path = "../titles_wikidata.rs"]
mod titles_wikidata;
#[path = "../tls_reload.rs"]
mod tls_reload;
#[path = "../two_factor.rs"]
mod two_factor;
#[path = "../updates_api.rs"]
mod updates_api;
#[path = "../usenet_api.rs"]
mod usenet_api;
#[path = "../viewer_role.rs"]
mod viewer_role;
#[path = "../web.rs"]
mod web;
#[path = "../webhook.rs"]
mod webhook;
#[path = "../x509_fixtures.rs"]
mod x509_fixtures;
