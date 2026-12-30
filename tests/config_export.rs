//! A settings column or table added without a decision about the configuration export fails here
//! (docs/specs/config-transfer.md). Every table is either exported, with each of its columns either
//! mapped to a field of the export or left out on purpose, or listed as not configuration.
//!
//! When this fails after a migration: if the new column is something the user configured, add a
//! field to `ConfigBackup` (src/http/routes/backup.rs, transfer.rs, transfer_settings.rs), restore it
//! in the same place, and map the column below to the field. If it is state, a secret or derived
//! data, list it as left out with the reason. Secrets are never exported.

use std::collections::{BTreeMap, BTreeSet};

use predatarr::db;

/// A column and what it maps to (a field of the file) or why it is left out.
type Columns = &'static [(&'static str, &'static str)];

/// A table, the columns the file holds, and the columns it leaves out.
const EXPORTED: &[(&str, Columns, Columns)] = &[
    (
        "instance",
        &[
            ("name", "BackupInstance.name"),
            ("kind", "BackupInstance.kind"),
            ("base_url", "BackupInstance.base_url"),
            ("settings_json", "BackupInstance.settings"),
        ],
        &[
            ("id", "key"),
            ("api_key_enc", "secret"),
            ("allow_http", "connection detail, a restore changes no URL"),
            ("enabled", "a restore never starts or stops an instance"),
            ("paused_reason", "state"),
            ("auth_retries", "state"),
            ("auth_retry_at", "state"),
            ("queue_client_id", "connection detail: client ids are local to this install"),
            ("version", "state"),
            ("created_at", "state"),
            ("updated_at", "state"),
        ],
    ),
    (
        "target",
        &[("name", "BackupTarget.definition"), ("definition_json", "BackupTarget.definition")],
        &[("id", "key"), ("updated_at", "state")],
    ),
    (
        "assignment",
        &[
            ("target_id", "BackupInstance.overrides"),
            ("arr_tag_id", "BackupInstance.overrides"),
            ("series_type", "BackupInstance.type_defaults"),
        ],
        &[("instance_id", "key"), ("position", "order")],
    ),
    (
        "indexer",
        &[
            ("name", "BackupIndexer.name"),
            ("protocol", "BackupIndexer.protocol"),
            ("base_url", "BackupIndexer.base_url"),
            ("api_path", "BackupIndexer.api_path"),
            ("allow_http", "BackupIndexer.allow_http"),
            ("enabled", "BackupIndexer.enabled"),
            ("priority", "BackupIndexer.priority"),
            ("timeout_s", "BackupIndexer.timeout_s"),
            ("queries_per_day", "BackupIndexer.queries_per_day"),
            ("grabs_per_day", "BackupIndexer.grabs_per_day"),
            ("min_interval_ms", "BackupIndexer.min_interval_ms"),
            ("max_concurrent", "BackupIndexer.max_concurrent"),
            ("rss_prefetch_minutes", "BackupIndexer.rss_prefetch_minutes"),
            ("ignores_ids", "BackupIndexer.ignores_ids"),
            ("cache_max_age_minutes", "BackupIndexer.cache_max_age_minutes"),
            ("queries_unit", "BackupIndexer.queries_unit"),
            ("grabs_unit", "BackupIndexer.grabs_unit"),
            ("use_reported_limits", "BackupIndexer.use_reported_limits"),
            ("account_ends_on", "BackupIndexer.account_ends_on"),
            ("multi_languages_json", "BackupIndexer.multi_languages"),
        ],
        &[
            ("id", "key"),
            ("account_told", "state"),
            ("api_key_enc", "secret"),
            ("legacy_proxy_url_enc", "secret"),
            ("learned_queries_per_day", "state: learned from the indexer again"),
            ("learned_at", "state"),
            ("proxy_id", "outbound proxies are not exported"),
            ("caps_json", "state"),
            ("caps_fetched_at", "state"),
            ("state", "state"),
            ("failures", "state"),
            ("backoff_until", "state"),
            ("last_error", "state"),
            ("last_ok_at", "state"),
            ("auth_retries", "state"),
            ("created_at", "state"),
            ("updated_at", "state"),
        ],
    ),
    (
        "indexer_link",
        &[
            ("enabled", "BackupLink.enabled"),
            ("categories_json", "BackupLink.categories"),
            ("enable_rss", "BackupLink.enable_rss"),
            ("enable_auto", "BackupLink.enable_auto"),
            ("enable_interactive", "BackupLink.enable_interactive"),
            ("min_seeders", "BackupLink.min_seeders"),
            ("priority", "BackupLink.priority"),
            ("tags_json", "BackupLink.tags"),
            ("titles_expand", "BackupLink.titles_expand"),
        ],
        &[
            ("indexer_id", "key"),
            ("instance_id", "key"),
            ("created_at", "state"),
            ("updated_at", "state"),
            ("arr_indexer_id", "state of the sync into the *arr"),
            ("desired_hash", "state"),
            ("last_synced_at", "state"),
            ("last_sync_error", "state"),
        ],
    ),
    (
        "indexer_sync",
        &[
            ("level", "BackupSync.level"),
            ("proxy_url", "BackupSync.proxy_url"),
            ("drift_check_hours", "BackupSync.drift_check_hours"),
            ("purge_before_hunt", "BackupSync.purge_before_hunt"),
        ],
        &[("instance_id", "key"), ("last_run_at", "state"), ("last_result_json", "state"), ("updated_at", "state")],
    ),
    (
        "usenet_provider",
        &[
            ("name", "BackupProvider.name"),
            ("host", "BackupProvider.host"),
            ("port", "BackupProvider.port"),
            ("username", "BackupProvider.username"),
            ("max_connections", "BackupProvider.max_connections"),
            ("pipeline_depth", "BackupProvider.pipeline_depth"),
            ("priority", "BackupProvider.priority"),
            ("enabled", "BackupProvider.enabled"),
            ("quota_gb", "BackupProvider.quota_gb"),
            ("quota_days", "BackupProvider.quota_days"),
            ("retention_days", "BackupProvider.retention_days"),
            ("account_ends_on", "BackupProvider.account_ends_on"),
        ],
        &[
            ("id", "key"),
            ("account_told", "state"),
            ("password_enc", "secret"),
            ("ca_pem", "an extra CA stays as it is here"),
            ("created_at", "state"),
            ("updated_at", "state"),
            ("quota_used_bytes", "state (what was used this period)"),
            ("quota_started", "state"),
        ],
    ),
    (
        "notify_channel",
        &[
            ("name", "BackupChannel.name"),
            ("kind", "BackupChannel.kind"),
            ("events", "BackupChannel.events"),
            ("enabled", "BackupChannel.enabled"),
        ],
        &[
            ("id", "key"),
            ("config_enc", "secret (the address and tokens)"),
            ("summary", "derived from the secret"),
            ("allow_http", "a restore never changes an address"),
            ("proxy_id", "outbound proxies are not exported"),
            ("last_sent_at", "state"),
            ("last_error", "state"),
            ("last_error_at", "state"),
            ("created_at", "state"),
            ("updated_at", "state"),
        ],
    ),
    (
        "download_client",
        &[
            ("name", "BackupDownloadClient.name"),
            ("kind", "BackupDownloadClient.kind"),
            ("category", "BackupDownloadClient.category"),
            ("enabled", "BackupDownloadClient.enabled"),
        ],
        &[
            ("id", "key"),
            ("base_url", "a restore changes no address"),
            ("allow_http", "connection detail, a restore changes no address"),
            ("username", "a restore changes no login"),
            ("secret_enc", "secret (the API key or password)"),
            ("proxy_id", "outbound proxies are not exported"),
            ("last_sent_at", "state"),
            ("last_error", "state"),
            ("last_error_at", "state"),
            ("created_at", "state"),
            ("updated_at", "state"),
        ],
    ),
    (
        "stream_settings",
        &[
            ("convert_video", "BackupStreamSettings.convert_video"),
            ("grab_check", "BackupStreamSettings.grab_check"),
            ("cast_http", "BackupStreamSettings.cast_http"),
            ("stream_per_user", "BackupStreamSettings.stream_per_user"),
            ("stream_total", "BackupStreamSettings.stream_total"),
            ("stream_idle_s", "BackupStreamSettings.stream_idle_s"),
            ("stream_detach_s", "BackupStreamSettings.stream_detach_s"),
            ("download_limit_mbps", "BackupStreamSettings.download_limit_mbps"),
            ("serve_limit_mbps", "BackupStreamSettings.serve_limit_mbps"),
            ("library_check_days", "BackupStreamSettings.library_check_days"),
        ],
        &[("id", "key"), ("proxy_id", "outbound proxies are not exported")],
    ),
    (
        "client_key",
        &[
            ("name", "BackupClient.name"),
            ("enabled", "BackupClient.enabled"),
            ("indexer_ids", "BackupClient.indexers"),
            ("categories", "BackupClient.categories"),
            ("min_seeders", "BackupClient.min_seeders"),
            ("requests_per_minute", "BackupClient.requests_per_minute"),
            ("grabs_per_day", "BackupClient.grabs_per_day"),
            ("queries_per_day", "BackupClient.queries_per_day"),
        ],
        &[
            ("id", "key"),
            ("key_enc", "secret: the user creates a key again"),
            ("created_at", "state"),
            ("rotated_at", "state"),
            ("last_used_at", "state"),
        ],
    ),
    (
        "title_yield_settings",
        &[
            ("trim", "BackupYield.trim"),
            ("min_queries", "BackupYield.min_queries"),
            ("min_grabs", "BackupYield.min_grabs"),
            ("window_days", "BackupYield.window_days"),
            ("off_sources", "BackupYield.off_sources"),
        ],
        &[("id", "key")],
    ),
    ("cache_settings", &[("max_age_secs", "BackupCache.max_age_minutes")], &[("id", "key")]),
    (
        "title_original",
        &[
            ("kind", "BackupOriginal.kind"),
            ("arr_id", "BackupOriginal.arr_id"),
            ("original_lang", "BackupOriginal.lang"),
        ],
        &[("instance_id", "key"), ("updated_at", "state")],
    ),
    (
        "title_audio",
        &[
            ("kind", "BackupAudio.kind"),
            ("arr_id", "BackupAudio.arr_id"),
            ("season", "BackupAudio.season"),
            ("lang", "BackupAudio.lang"),
        ],
        &[("instance_id", "key"), ("updated_at", "state")],
    ),
    (
        "series_ignore",
        &[
            ("series_arr_id", "BackupSeriesIgnore.series_arr_id"),
            ("until", "BackupSeriesIgnore.until"),
            ("reason", "BackupSeriesIgnore.reason"),
        ],
        &[("instance_id", "key"), ("created_at", "state")],
    ),
    ("retention_settings", &[("settings_json", "ConfigBackup.retention")], &[("id", "key")]),
    (
        "update_check",
        &[("enabled", "ConfigBackup.update_check")],
        &[
            ("id", "key"),
            ("last_run_at", "state"),
            ("last_ok_at", "state"),
            ("last_error", "state"),
            ("releases_json", "state"),
        ],
    ),
    (
        "backup_schedule",
        &[("settings_json", "ConfigBackup.snapshot_schedule")],
        &[
            ("id", "key"),
            ("updated_at", "state"),
            ("last_run_at", "state"),
            ("last_ok_at", "state"),
            ("last_error", "state"),
            ("last_bytes", "state"),
        ],
    ),
    ("discovery_settings", &[("settings_json", "ConfigBackup.discovery_settings")], &[("id", "key")]),
    (
        "discovery_rule",
        &[("position", "BackupRule.position"), ("definition_json", "BackupRule.definition")],
        &[("id", "key"), ("name", "inside the definition"), ("updated_at", "state")],
    ),
];

const NOT_EXPORTED: &[(&str, &str)] = &[
    ("ai_key", "secret or sign-in state, never exported"),
    ("api_key", "secret or sign-in state, never exported"),
    ("user", "secret or sign-in state, never exported"),
    ("user_recovery_code", "secret or sign-in state, never exported"),
    ("user_totp", "secret or sign-in state, never exported"),
    ("saved_view", "a person's own Findings filters; users are not in the file, so it has nobody to give them to"),
    ("former_viewer", "names of viewers that are gone; users are not in the file"),
    ("moment", "a person's own marks in saved videos; users are not in the file, so it has nobody to give them to"),
    ("session", "secret or sign-in state, never exported"),
    ("login_challenge", "secret or sign-in state, never exported"),
    ("passkey", "secret or sign-in state, never exported"),
    ("passkey_challenge_used", "secret or sign-in state, never exported"),
    ("proxy_key", "secret or sign-in state, never exported"),
    ("arr_webhook", "secret or sign-in state, never exported"),
    ("bazarr", "secret or sign-in state, never exported"),
    ("media_server", "secret or sign-in state, never exported"),
    ("proxy_server", "secret or sign-in state, never exported"),
    (
        "dub_override",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "item_waiver",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "nzb_folder",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "nzb_library",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    ("nzb_offline", "a copy on this server's disk, fetched from elsewhere; downloaded again where it is wanted"),
    (
        "nzb_poster",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "nzb_start",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "nzb_subtitle",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "stream_position",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "anime_manual_mapping",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "anime_manual_movie_mapping",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "item_hunt",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    (
        "group_block",
        "a decision about one title or file, kept in the database (the snapshot holds it), not configuration",
    ),
    ("title_alias", "manual rows are exported with the title aliases"),
    ("arr_change", "history, statistics and logs"),
    ("arr_request", "history, statistics and logs"),
    ("arr_request_release", "history, statistics and logs"),
    ("audit", "history, statistics and logs"),
    ("client_usage", "history, statistics and logs"),
    ("filter_day", "history, statistics and logs"),
    ("grab", "history, statistics and logs"),
    ("grab_offer", "history, statistics and logs"),
    ("hunt", "history, statistics and logs"),
    ("indexer_call", "history, statistics and logs"),
    ("indexer_call_hour", "history, statistics and logs"),
    ("indexer_request", "history, statistics and logs"),
    ("indexer_take_hour", "history, statistics and logs"),
    ("indexer_usage", "history, statistics and logs"),
    ("indexer_usage_hour", "history, statistics and logs"),
    ("integrity_check", "history, statistics and logs"),
    ("item_outcome", "history, statistics and logs"),
    ("log_stored", "history, statistics and logs"),
    ("proxy_answer", "history, statistics and logs"),
    ("queue_action", "history, statistics and logs"),
    ("queue_left", "history, statistics and logs"),
    ("episode_offset", "history, statistics and logs"),
    ("queue_seen", "history, statistics and logs"),
    ("quality_claim", "history, statistics and logs"),
    ("release_check", "history, statistics and logs"),
    ("stats_snapshot", "history, statistics and logs"),
    ("stats_snapshot_hour", "history, statistics and logs"),
    ("stats_snapshot_target", "history, statistics and logs"),
    ("version_seen", "history, statistics and logs"),
    ("title_rename_log", "history, statistics and logs"),
    ("title_stat", "history, statistics and logs"),
    ("title_yield", "history, statistics and logs"),
    ("dub_check", "history, statistics and logs"),
    ("dub_refusal", "history, statistics and logs"),
    ("dub_search", "history, statistics and logs"),
    ("dub_seen", "history, statistics and logs"),
    ("discovery_run", "history, statistics and logs"),
    ("discovery_decision", "history, statistics and logs"),
    ("anime_candidate", "library, caches and what was fetched from elsewhere"),
    ("anime_mapping", "library, caches and what was fetched from elsewhere"),
    ("anime_relation", "library, caches and what was fetched from elsewhere"),
    ("arr_cache", "library, caches and what was fetched from elsewhere"),
    ("arr_delay", "library, caches and what was fetched from elsewhere"),
    ("arr_formats", "library, caches and what was fetched from elsewhere"),
    ("arr_health", "library, caches and what was fetched from elsewhere"),
    ("cache_body", "library, caches and what was fetched from elsewhere"),
    ("cache_entry", "library, caches and what was fetched from elsewhere"),
    ("checkpoint", "library, caches and what was fetched from elsewhere"),
    ("file_cache", "library, caches and what was fetched from elsewhere"),
    ("search_image", "library, caches and what was fetched from elsewhere"),
    ("search_image_set", "library, caches and what was fetched from elsewhere"),
    ("search_nzb", "library, caches and what was fetched from elsewhere"),
    ("search_nzb_info", "library, caches and what was fetched from elsewhere"),
    ("finding", "library, caches and what was fetched from elsewhere"),
    ("id_list", "library, caches and what was fetched from elsewhere"),
    ("item", "library, caches and what was fetched from elsewhere"),
    ("item_fts", "library, caches and what was fetched from elsewhere"),
    ("item_fts_config", "library, caches and what was fetched from elsewhere"),
    ("item_fts_data", "library, caches and what was fetched from elsewhere"),
    ("item_fts_docsize", "library, caches and what was fetched from elsewhere"),
    ("item_fts_idx", "library, caches and what was fetched from elsewhere"),
    ("item_ghost", "library, caches and what was fetched from elsewhere"),
    ("library_file", "library, caches and what was fetched from elsewhere"),
    ("library_title", "library, caches and what was fetched from elsewhere"),
    ("media_title", "library, caches and what was fetched from elsewhere"),
    ("queue_item", "library, caches and what was fetched from elsewhere"),
    ("rss_feed", "library, caches and what was fetched from elsewhere"),
    ("title_gap", "library, caches and what was fetched from elsewhere"),
    ("title_source_state", "library, caches and what was fetched from elsewhere"),
];

#[tokio::test]
async fn every_table_and_column_is_exported_or_left_out_on_purpose() {
    let pool = db::open_memory().await.unwrap();
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
            .fetch_all(&pool)
            .await
            .unwrap();
    let exported: BTreeMap<&str, _> = EXPORTED.iter().map(|(t, m, l)| (*t, (m, l))).collect();
    let skipped: BTreeSet<&str> = NOT_EXPORTED.iter().map(|(t, _)| *t).collect();
    assert!(exported.keys().all(|t| !skipped.contains(t)), "a table is both exported and not exported");

    let mut problems = Vec::new();
    for table in &tables {
        if table == "_sqlx_migrations" || skipped.contains(table.as_str()) {
            continue;
        }
        let Some((mapped, left_out)) = exported.get(table.as_str()) else {
            problems.push(format!("table {table}: not in EXPORTED or NOT_EXPORTED"));
            continue;
        };
        let cols: Vec<String> =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT name FROM pragma_table_info('{table}')")))
                .fetch_all(&pool)
                .await
                .unwrap();
        for c in &cols {
            let known = mapped.iter().any(|(n, _)| n == c) || left_out.iter().any(|(n, _)| n == c);
            if !known {
                problems.push(format!("column {table}.{c}: neither exported nor left out"));
            }
        }
        for (c, _) in mapped.iter().chain(left_out.iter()) {
            if !cols.iter().any(|x| x == c) {
                problems.push(format!("{table}.{c} is listed here but is not a column"));
            }
        }
    }
    for t in exported.keys().chain(skipped.iter()) {
        if !tables.iter().any(|x| x == t) {
            problems.push(format!("table {t} is listed here but does not exist"));
        }
    }
    assert!(problems.is_empty(), "the configuration export does not cover the schema:\n{}", problems.join("\n"));
}

/// The fields the mapping names exist in the export's schema, so a rename or a removal there fails.
#[test]
fn every_mapped_field_exists_in_the_export_schema() {
    let doc = serde_json::to_value(predatarr::http::openapi()).unwrap();
    let schemas = &doc["components"]["schemas"];
    let mut missing = Vec::new();
    for (table, mapped, _) in EXPORTED {
        for (column, field) in *mapped {
            let (schema, prop) = field.split_once('.').unwrap();
            if schemas[schema]["properties"][prop].is_null() {
                missing.push(format!("{table}.{column} -> {field}"));
            }
        }
    }
    assert!(missing.is_empty(), "export fields that do not exist:\n{}", missing.join("\n"));
}

/// A client key is exported by its settings, never by its key.
#[test]
fn the_export_has_no_key_material_fields() {
    let doc = serde_json::to_value(predatarr::http::openapi()).unwrap();
    let schemas = &doc["components"]["schemas"];
    for schema in
        ["BackupClient", "BackupIndexer", "BackupProvider", "BackupChannel", "BackupInstance", "BackupStreamSettings"]
    {
        for name in schemas[schema]["properties"].as_object().unwrap().keys() {
            let n = name.to_lowercase();
            assert!(
                !(n.contains("key") && !n.contains("keys"))
                    && !n.contains("password")
                    && !n.contains("token")
                    && !n.contains("secret"),
                "{schema}.{name} looks like a secret in the configuration export"
            );
        }
    }
}
