/**
 * Generated from openapi.json by examples/gen_types (`cargo run --example gen_types`).
 * Do not make direct changes to the file.
 */

export interface paths {
    "/api/v1/ai-keys": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Read-only keys for AI agents: they open `/api/v1/ai` and nothing else. Only their hash is stored. */
        get: operations["list_ai_keys"];
        put?: never;
        post: operations["create_ai_key"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/ai-keys/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        delete: operations["delete_ai_key"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/api-keys": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_api_keys"];
        put?: never;
        post: operations["create_api_key"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/api-keys/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        delete: operations["delete_api_key"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/audit": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The audit log: logins, user, key, instance and target changes. Newest first. */
        get: operations["list_audit"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/2fa": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Whether the signed-in user has a second factor, and how many recovery codes are left. */
        get: operations["two_factor_status"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/2fa/disable": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Turn the second factor off. Takes the password and a code. */
        post: operations["two_factor_disable"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/2fa/enable": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Finish the setup with a code from the app. Signs out every other session and returns the
         *     recovery codes, this once.
         */
        post: operations["two_factor_enable"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/2fa/recovery-codes": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Replace the recovery codes; the old ones stop working. Takes the password and a code. */
        post: operations["two_factor_recovery_codes"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/2fa/setup": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Start setting up an authenticator app: a new secret, off until confirmed with a code. */
        post: operations["two_factor_setup"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/login": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Sign in with username and password; sets the session cookie. */
        post: operations["login"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/login/2fa": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Finish a sign-in with the code from the app or a recovery code; sets the session cookie. */
        post: operations["login_code"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/logout": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** End the current session and clear the cookie. */
        post: operations["logout"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/me": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The authenticated principal. */
        get: operations["me"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/passkeys": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The signed-in user's passkeys. */
        get: operations["list_passkeys"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/passkeys/login": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Finish a sign-in with a passkey; sets the session cookie. */
        post: operations["passkey_login"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/passkeys/login/options": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Start a sign-in with a passkey. */
        post: operations["passkey_login_options"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/passkeys/register": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Finish adding a passkey with what the authenticator made. */
        post: operations["passkey_register"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/passkeys/register/options": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Start adding a passkey. Takes the password and, with two-factor sign-in on, a code. */
        post: operations["passkey_register_options"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/auth/passkeys/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /** Remove one of the signed-in user's passkeys. The session is enough: it only narrows who gets in. */
        delete: operations["delete_passkey"];
        options?: never;
        head?: never;
        /** Rename one of the signed-in user's passkeys. */
        patch: operations["rename_passkey"];
        trace?: never;
    };
    "/api/v1/auth/password": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Change the signed-in user's password. Revokes all their other sessions. */
        post: operations["change_password"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/backup/config": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The secret-free configuration of this predatarr. */
        get: operations["export_config"];
        put?: never;
        /**
         * Apply a configuration backup to this predatarr. Targets are matched by name and
         *     replaced; instances are matched by name and kind and get the backed-up settings
         *     and assignments. Nothing is deleted, and no API key or URL in use changes: an index
         *     sync keeps its level, and only one that is off takes the saved address.
         */
        post: operations["restore_config"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/backup/database": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Download a consistent snapshot of the SQLite database. It excludes sessions,
         *     predatarr API keys and the indexer cache; the *arr API keys in it are encrypted
         *     under the secret key file, so a restore needs that file too.
         */
        get: operations["download_database"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/backup/schedule": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The snapshot schedule, what the last snapshot did and the snapshots kept. */
        get: operations["get_schedule"];
        /**
         * Replace the snapshot schedule (a field left out takes its default). The schedule counts from
         *     now; snapshots the new settings no longer keep go after the next snapshot.
         */
        put: operations["put_schedule"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/backup/snapshots": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Write a snapshot into the backups directory now, then delete what the settings no longer keep.
         *     Runs in the background: the schedule reports when it is done.
         */
        post: operations["take_snapshot"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/backup/snapshots/{name}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Download a stored snapshot. */
        get: operations["download_snapshot"];
        put?: never;
        post?: never;
        /** Delete a stored snapshot. */
        delete: operations["delete_snapshot"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/cache": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["cache_stats"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/cache/purge": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["purge_cache"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/cache/settings": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put: operations["put_cache_settings"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/client-keys": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_clients"];
        put?: never;
        post: operations["create_client"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/client-keys/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put: operations["update_client"];
        post?: never;
        delete: operations["delete_client"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/client-keys/{id}/rotate": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["rotate_client"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/collections": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Film series with a part in the library and one that is not. */
        get: operations["collections"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/actions": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["discovery_actions"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/candidates": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_list_candidates"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/candidates/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_get_candidate"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/candidates/{id}/cover": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_candidate_cover"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/candidates/{id}/tmdb-suggestions": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_tmdb_suggestions"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/candidates/{id}/tvdb-suggestions": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_tvdb_suggestions"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/radarr/{id}/options": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_radarr_options"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/rules": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_list_rules"];
        put?: never;
        post: operations["discovery_create_rule"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/rules/preview": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["discovery_preview_rule"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/rules/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_get_rule"];
        put: operations["discovery_update_rule"];
        post?: never;
        delete: operations["discovery_delete_rule"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/run": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["discovery_run_now"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/settings": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_get_settings"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch: operations["discovery_patch_settings"];
        trace?: never;
    };
    "/api/v1/discovery/sonarr/{id}/options": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_sonarr_options"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/discovery/status": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["discovery_status"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/download-clients": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Every download client. */
        get: operations["list_download_clients"];
        put?: never;
        /** Adds a download client. */
        post: operations["create_download_client"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/download-clients/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /**
         * Changes a download client. The stored key stays unless a new one is given, and a new one is
         *     required when the address, user name or proxy changes: a stored key never goes to a new place.
         */
        put: operations["update_download_client"];
        post?: never;
        delete: operations["delete_download_client"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/download-clients/{id}/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Asks the client for its version and tries the login, without adding anything. */
        post: operations["test_download_client"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/events": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Live updates: `item.updated`, `hunt.updated`, `queue.updated`, `sync.progress`,
         *     `instance.status`, `discovery.updated`, and `log` (info and above).
         */
        get: operations["events"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/group-blocks/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /** Let a group through again for its title. */
        delete: operations["delete_group_block"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/health": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Liveness. Public, so it reveals nothing, not even the version. */
        get: operations["health"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/hunts": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Search and rescan commands predatarr sent, newest first. */
        get: operations["list_hunts"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_indexers"];
        put?: never;
        post: operations["create_indexer"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/answers": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Smart indexing statistics (spec §8.4): every answer predatarr gave the *arr, per UTC hour. */
        get: operations["indexer_answers"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/bulk": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Enable, disable, delete, edit or link several indexers at once (spec §10): one request, one
         *     audit entry per indexer changed. Enable, disable and edit are one statement; deletes and links go
         *     one indexer at a time, so a failure part-way still logs and syncs the ones done.
         */
        post: operations["bulk_indexers"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/overlap": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** What each indexer alone brought (indexer-proxy spec §8.3.1). */
        get: operations["indexer_overlap"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/requests": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The request log (spec §8.5): every query and grab Radarr and Sonarr sent through predatarr and
         *     every RSS prefetch, newest first, with where the answer came from and how long it took. Keeps
         *     the newest 100 000 requests of the last 30 days.
         */
        get: operations["indexer_requests"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/requests/arr/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * What one *arr request got (spec §8.6): the request, each indexer's answer, the indexers left
         *     out and why, and every release with what predatarr did to it (sent, renamed, filtered out and
         *     by which rule). Kept for the newest 3 000 requests of the last 7 days.
         */
        get: operations["arr_request"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/stats": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["indexer_stats"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Fetch the indexer's capabilities now (not from the cache), then run one search to check the key. */
        post: operations["test_indexer"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_indexer"];
        put: operations["update_indexer"];
        post?: never;
        delete: operations["delete_indexer"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/{id}/learned-limit": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /** Forget the daily query limit learned from the indexer's rate limiting (spec §8.2). */
        delete: operations["reset_learned_limit"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/indexers/{id}/usage": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["indexer_usage"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_instances"];
        put?: never;
        post: operations["create_instance"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Test a connection before saving it (or with the stored key of an instance). */
        post: operations["test_draft"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_instance"];
        put?: never;
        post?: never;
        delete: operations["delete_instance"];
        options?: never;
        head?: never;
        patch: operations["update_instance"];
        trace?: never;
    };
    "/api/v1/instances/{id}/accept-library": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Accept a library answer the sync held back because it had far fewer items than are stored, and
         *     apply it with a sync now. 409 `nothing_held` when no answer is held.
         */
        post: operations["accept_library"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/assignments": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_assignments"];
        put: operations["put_assignments"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/bazarr": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_bazarr"];
        put: operations["put_bazarr"];
        post?: never;
        delete: operations["delete_bazarr"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/bazarr/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Test a Bazarr connection before saving it, or the stored one. */
        post: operations["test_bazarr"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/delay": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_delay"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/delay/apply": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["apply_delay"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/delay/remove": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["remove_delay"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/detach": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** What a detach would take back from the *arr (SPEC §7.15). Reads only. */
        get: operations["detach_preview"];
        put?: never;
        /**
         * Take back what predatarr wrote to the *arr, in one step, and pause the instance (`detached`).
         *     A part that fails is reported with its code; the others still run.
         */
        post: operations["detach_instance"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/extra-files": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_extra_files"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/extra-files/fix": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["fix_extra_files"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/extra-files/undo": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["undo_extra_files"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/formats": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_formats"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/formats/apply": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["apply_formats"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/formats/remove": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["remove_formats"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/group-blocks": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The groups left out for the instance's titles, newest first, a page at a time. */
        get: operations["list_group_blocks"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/health": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["instance_health"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/hunt": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Start a hunt cycle now, ahead of the schedule. Returns at once; the cycle
         *     plans and sends searches under the usual caps and schedule window.
         */
        post: operations["hunt_instance"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/indexer-sync": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_sync_settings"];
        put: operations["put_sync_settings"];
        post: operations["run_sync"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/indexer-sync/preview": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["sync_preview"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/indexers": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_links"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/indexers/{indexer_id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put: operations["put_link"];
        post?: never;
        delete: operations["delete_link"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/pause": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["pause_instance"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/preflight": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["instance_preflight"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/propers": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_propers"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/propers/fix": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["fix_propers"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/propers/undo": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["undo_propers"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/proxy-key": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["proxy_key_status"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/proxy-key/rotate": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Create or replace the key this instance presents to `/torznab`. The old key stops working at
         *     once. Without a body, or with `null`, it does what `{"create_only": false}` does.
         */
        post: operations["rotate_proxy_key"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/queue-client": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The linked client and its queue, read now. */
        get: operations["get_queue_client"];
        /** Link a saved download client to the instance (or unlink it), then read its queue. */
        put: operations["put_queue_client"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/queue/scan": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Scan the instance's download queue now. Returns at once. */
        post: operations["scan_queue"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/release-filter": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["filter_report"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/release-filter/diagnostics": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Why the release filter kept releases it was not sure about (spec §7.1): since the server started,
         *     in memory. The Release filter page and the AI API read it.
         */
        get: operations["filter_diagnostics"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/release-filter/explain": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["filter_explain"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/release-filter/rules": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["filter_rules"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/reset-exhausted": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Give every exhausted or looping item of the instance another chance now: attempts and cooldown are
         *     cleared, and the next cycles hunt them again under the usual caps. Works on the whole library
         *     at once, however large; resetting items one by one goes through `/items/actions`.
         */
        post: operations["reset_exhausted"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/resume": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["resume_instance"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/series/{series}/ignore": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /**
         * Ignore a whole series: its episodes now and the ones added later, until a date or for good.
         *     Undo with `DELETE`. An episode ignored on its own keeps that ignore while it lasts.
         */
        put: operations["put_series_ignore"];
        post?: never;
        /** Undo a series' ignore. */
        delete: operations["delete_series_ignore"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/sync": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Start a full sync now. Returns at once; poll the instance for progress. */
        post: operations["sync_instance"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/tags": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["instance_tags"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["test_instance"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/webhook": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_webhook"];
        put: operations["put_webhook"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/webhook/preview": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["webhook_preview"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/webhook/rotate": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["rotate_webhook"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/instances/{id}/webhook/sync": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["sync_webhook"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_items"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/actions": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["item_actions"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/facets": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["item_facets"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/group-hunt": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Hunt a whole season, or every season, of a series with season searches: one search unit per
         *     season, however many of its episodes need a fix. Sonarr only.
         */
        post: operations["group_hunt"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/qualities": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The quality names of the items' files, most common first, for the `quality` filter. */
        get: operations["item_qualities"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/release-checks": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Check up to 20 items for releases, one after the other, in the background. A check that is
         *     recent for the item's current file is not repeated, and the batch stops short of the hourly and
         *     daily search limits. Poll the items (or listen for `item.updated`) for the results.
         */
        post: operations["release_checks"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_item"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/{id}/audio-language": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /**
         * Set or clear the language of audio that carries no language tag, for the item's movie or series or
         *     for its season (SPEC §4.4.1). A tagged track keeps its tag. Stored here only, laid over every sync,
         *     later files included; the *arr is never changed. The instance is evaluated again.
         */
        put: operations["put_audio_language"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/{id}/original-language": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /**
         * Set or clear the original language of the item's movie or series. Stored here only, laid over
         *     every sync; the *arr is never changed. The instance is evaluated again.
         */
        put: operations["put_original_language"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/{id}/poster": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The item's poster, fetched from the *arr. */
        get: operations["item_poster"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/{id}/release-check": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Ask the *arr which releases it finds for the item and judge them against the
         *     target; nothing is grabbed. Runs in the background: poll the item for the result.
         */
        post: operations["release_check"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/{id}/release-check/take": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Have the *arr grab the best release the item's last release check found: one that fixes the item
         *     and that the *arr itself accepts. Works for half an hour after the check (`takeable_until`), and
         *     costs no search.
         */
        post: operations["take_release"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/items/{id}/waiver": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /**
         * Set what the hunt leaves alone for an item (SPEC §4.4), replacing what was set, except that a
         *     Bazarr confirmation of the current file stays unless the file is accepted. Nothing waived (and
         *     no such confirmation) removes the waiver. The instance is evaluated again, as after a rule change.
         */
        put: operations["put_waiver"];
        post?: never;
        /** Remove an item's waiver: it is judged and hunted as any other again. */
        delete: operations["delete_waiver"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/kept-nzbs": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The NZBs the manual search kept, newest first, at most 5000. The names are searched in the browser,
         *     so no search word travels in an address.
         */
        get: operations["list_kept_nzbs"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/kept-nzbs/{key}/download": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The NZB as the indexer delivered it. */
        get: operations["download_kept_nzb"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/kept-nzbs/{key}/save": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Saves a kept NZB to the NZB Library without starting a stream. Saving the same NZB again answers
         *     with its entry.
         */
        post: operations["save_kept_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/kept-nzbs/{key}/stream": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Starts a stream of a kept NZB, or joins the one running. No search, no indexer, no grab. */
        post: operations["stream_kept_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/languages": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Every language predatarr knows, for the language picker. */
        get: operations["languages"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_library"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library/facets": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["library_facets"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library/formats": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["library_formats"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library/storage": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * What fills the disks: the matching files by instance, quality and target, and the titles that take
         *     the most.
         */
        get: operations["library_storage"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_library_title"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library/{id}/dubs": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_dubs"];
        put: operations["put_dubs"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library/{id}/images/{cover}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** A cover of the title, from predatarr's cache (fetched from the *arr the first time). */
        get: operations["library_image"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library/{id}/original-language": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /** The same for a movie or series of the library browser. */
        put: operations["put_title_original_language"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/library/{id}/refresh": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Read the title from the *arr again now (in the background); `fresh_at` moves when it is done. */
        post: operations["refresh_library_title"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/logs": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The newest log entries (an in-memory ring of 10 000). */
        get: operations["list_logs"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/logs/download": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The log as a file: the same entries the Logs page shows (or the stored warnings), with
         *     credentials replaced by `[redacted]` and the search matched against the scrubbed text.
         */
        get: operations["download"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/logs/level": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_level"];
        /**
         * Change what is logged, now, until the next restart (then `PREDATARR_LOG` applies again: a debug
         *     level left on by mistake does not outlive a restart). Audited.
         */
        put: operations["put_level"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/logs/stored": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Warnings and errors kept across restarts, newest last. */
        get: operations["stored"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/lookup": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["lookup_titles"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/lookup/add": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["lookup_add"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/lookup/cover": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["lookup_cover"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/lookup/search": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["lookup_search"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/media-servers": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Every media server. */
        get: operations["list_servers"];
        put?: never;
        /** Adds a media server. */
        post: operations["create_server"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/media-servers/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /**
         * Changes a media server. Without `config` the stored one stays, and must still pass under the
         *     new `allow_http`.
         */
        put: operations["update_server"];
        post?: never;
        delete: operations["delete_server"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/media-servers/{id}/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Asks the server something that needs the key, also when it is switched off. */
        post: operations["test_server"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/moments": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Every moment the caller saved, newest first. */
        get: operations["list_moments"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/moments/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Where one of the caller's moments is. */
        get: operations["get_moment"];
        put?: never;
        post?: never;
        delete: operations["delete_moment"];
        options?: never;
        head?: never;
        /** Changes a moment's note. */
        patch: operations["update_moment"];
        trace?: never;
    };
    "/api/v1/notifications": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Every channel. */
        get: operations["list_channels"];
        put?: never;
        /** Adds a channel. */
        post: operations["create_channel"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/notifications/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /**
         * Changes a channel. Without `config` the stored one stays, and must still pass under the new
         *     `allow_http`.
         */
        put: operations["update_channel"];
        post?: never;
        delete: operations["delete_channel"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/notifications/{id}/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Sends a test message now, also on a channel that is switched off. */
        post: operations["test_channel"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_saved_nzbs"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/delete": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Deletes NZBs and folders. What is gone already is skipped. The NZBs in a deleted folder go to
         *     Unsorted, unless they are named too.
         */
        post: operations["delete_many_nzbs"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/folders": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_nzb_folders"];
        put?: never;
        post: operations["create_nzb_folder"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/folders/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /** Deletes the folder and the folders inside it. The NZBs they held go to Unsorted. */
        delete: operations["delete_nzb_folder"];
        options?: never;
        head?: never;
        patch: operations["rename_nzb_folder"];
        trace?: never;
    };
    "/api/v1/nzb-library/folders/{id}/icon": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /** Shows an icon of the library instead of the plain folder or an image. */
        put: operations["set_nzb_folder_icon"];
        post?: never;
        /** Back to the plain folder icon, from an icon or an image. */
        delete: operations["clear_nzb_folder_icon"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/folders/{id}/image": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The uploaded image of a folder. */
        get: operations["get_nzb_folder_image"];
        /** Shows an uploaded image instead of an icon. */
        put: operations["set_nzb_folder_image"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/folders/{id}/move": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Moves a folder with all it holds. */
        post: operations["move_nzb_folder"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/move": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Moves NZBs and folders into one folder: all of them, or none when one of them cannot go there. */
        post: operations["move_many_nzbs"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/suggest": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** What the suggestions would change, for the whole library or the entries named. Nothing is changed. */
        post: operations["suggest_nzb_names"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/suggest/apply": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Applies the suggestions the user ticked, recomputed on the server. Folders are created as needed,
         *     one per name.
         */
        post: operations["apply_nzb_suggestions"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        delete: operations["delete_saved_nzb"];
        options?: never;
        head?: never;
        patch: operations["rename_saved_nzb"];
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/check": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Asks whether a saved NZB is still on Usenet now. */
        post: operations["check_saved_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/download": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The NZB as the indexer delivered it. */
        get: operations["download_saved_nzb"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/move": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Moves an entry to a folder. */
        post: operations["move_saved_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/offline": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /** Downloads an entry to this server, or retries one that failed or lacks articles. */
        put: operations["keep_offline"];
        post?: never;
        /** Removes an entry's copy from this server, stopping its download. The entry stays. */
        delete: operations["remove_offline"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/poster": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The poster of an entry. */
        get: operations["get_nzb_poster"];
        /** Sets or replaces the poster the list shows for an entry. */
        put: operations["set_nzb_poster"];
        post?: never;
        /** Takes an entry's poster away. */
        delete: operations["clear_nzb_poster"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/replace": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Swaps the entry's NZB for the one of a search row, once the providers are checked to have it.
         *     The entry keeps its id, name, folder, poster, saved subtitles, place and watched mark; its
         *     availability is checked afresh, what its last start left is dropped, and a copy on this server is
         *     downloaded again from the new NZB.
         */
        post: operations["replace_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/replacement-search": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Starts a manual search of every enabled indexer for the entry's film or episode. */
        post: operations["replacement_search"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/replacements": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * The releases of the entry's film or episode the search found, Usenet with a link, best first
         *     (as for "Try another copy": newest first, the entry's own release left out when its name matches).
         */
        post: operations["replacements"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/send": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Sends a saved NZB to a download client or pushes it to an *arr. */
        post: operations["send_saved_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/stream": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Starts a stream of an entry, or joins the one running. No search, no indexer, no grab. */
        post: operations["stream_saved_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/nzb-library/{id}/watched": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /** Marks a whole library entry watched or not. */
        put: operations["set_entry_watched"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/positions/{key}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Where this principal stopped in a release. */
        get: operations["get_position"];
        /** Saves where this principal is in a release. */
        put: operations["put_position"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/prowlarr/inventory": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * List Prowlarr's indexers and say which ones predatarr can proxy. Nothing is stored or changed,
         *     in Prowlarr or here.
         */
        post: operations["inventory"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/proxies": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Every saved proxy; passwords stay out. */
        get: operations["list_proxies"];
        put?: never;
        post: operations["create_proxy"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/proxies/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Try a proxy: tunnel to a public test server with TLS verified, and read which address came out.
         *     Nothing but this button calls that server. Answers 200 with `ok: false` when the proxy fails.
         */
        post: operations["test_proxy"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/proxies/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put: operations["update_proxy"];
        post?: never;
        delete: operations["delete_proxy"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/actions": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Imports and removals, latest change first. */
        get: operations["list_actions"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/actions/{id}/approve": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Let predatarr carry out a proposed import or removal. It is judged once
         *     more right before it runs, so it can still expire.
         */
        post: operations["approve_action"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/actions/{id}/dismiss": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Turn a proposal down. predatarr doesn't propose that download again. */
        post: operations["dismiss_action"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/actions/{id}/undismiss": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Take a dismissal back: predatarr may propose that download again at its next scan. */
        post: operations["undismiss_action"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/entries": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** What is in the *arr queues, as of each instance's last scan. */
        get: operations["list_entries"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/entries/{instance}/{queue_id}/decide": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Act on a download in the queue by hand (queue-automation spec §5.7). Import and remove become
         *     approved manual actions that the instance's next scan runs; the answer is that action.
         */
        post: operations["decide_entry"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/episode-offsets": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The confirmed episode numberings, newest first. */
        get: operations["list_episode_offsets"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/episode-offsets/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /** Forget a confirmed numbering: the next download numbered like that is asked about again. */
        delete: operations["delete_episode_offset"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/pending": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The navigation's badge, on every page: the number alone, however many are open. */
        get: operations["pending"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/quality-claims": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Every file of a finished download predatarr listed, with what its release name claimed and
         *     what the *arr read from it, newest first. Evidence for release-filter rules; nothing is
         *     filtered on it.
         */
        get: operations["list_quality_claims"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/queue/quality-claims/summary": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The claims grouped the ways a release-filter rule could key on: `claimed → file` qualities,
         *     release-name markers, release groups and indexers, each with files and downloads per verdict.
         *     A marker is only worth a rule where nearly all of its files are `lower`.
         */
        get: operations["quality_claims_summary"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/ready": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Readiness: the database answers a query and every migration this build ships is applied. Public
         *     like `/health` and just as terse; a load balancer or orchestrator uses it to hold traffic back.
         */
        get: operations["ready"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/retention": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_retention"];
        /** Replace the settings (a field left out takes its default) and delete what they no longer keep. */
        put: operations["put_retention"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Starts a search of every chosen indexer; they are paged through in the background until each has
         *     given everything it has for the query (docs/specs/indexer-proxy.md §8.7).
         */
        post: operations["manual_search"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search/download/{indexer}/{token}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The release file behind a link from `/search`, as an attachment. Counts against the indexer's
         *     grab budget like a grab by the *arr.
         */
        get: operations["manual_download"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search/images": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Downloads the pictures of releases found with the manual search, in the background. Releases
         *     whose pictures are cached or already in work are not fetched again.
         */
        post: operations["load_images"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search/images/state": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Where the pictures of releases stand, for polling while they load. */
        post: operations["image_state"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search/images/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** One cached picture, with the type its bytes show. */
        get: operations["search_image"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search/send": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Sends a release found by the manual search. A push to an *arr keeps the NZB in the library first
         *     (Unsorted): the *arr has to fetch it from predatarr.
         */
        post: operations["send_found_release"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** How a search is going: its state and, per indexer, the pages and releases so far. */
        get: operations["search_status"];
        put?: never;
        post?: never;
        /** Stops a running search and drops it. */
        delete: operations["search_cancel"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search/{id}/releases": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * One page of a search's releases, sorted, filtered and text-searched on the server, with the facet
         *     counts.
         */
        post: operations["search_releases"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/search/{id}/stop": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Stops a running search and keeps the releases it has collected (state `cancelled`); a search that
         *     is already finished is left as it is.
         */
        post: operations["search_stop"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/send-targets": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Where a release can be sent now. The GUI shows its Send buttons only when this is not empty. */
        get: operations["send_targets"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/series-ignores": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Every series ignored now, with when it ends. */
        get: operations["list_series_ignores"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/sessions": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_sessions"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/sessions/revoke-others": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Sign the signed-in user out everywhere but here. */
        post: operations["revoke_other_sessions"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/sessions/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        delete: operations["delete_session"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stats": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["stats"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stats/compliance": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The share of files that meet their target, per day. */
        get: operations["compliance"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stats/forecast": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["forecast"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stats/history": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["history"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stats/outcomes": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["outcomes"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Starts preparing a release for playback, or returns the stream already running for it. */
        post: operations["start_stream"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/nzb": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Starts playing an NZB given as text or as an address. */
        post: operations["start_own_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** How far along a stream is, and what it offers once ready. */
        get: operations["get_stream"];
        put?: never;
        post?: never;
        /** Stops a stream and frees its connections. */
        delete: operations["stop_stream"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/another": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Swaps the stream for another release of the same film or episode from its search, checked for
         *     completeness first. The old stream stops only once a new one starts.
         */
        post: operations["another_copy"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/browse": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Takes the stream back to the list of its files. */
        post: operations["browse_files"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/cast": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** A link for another device to play this stream. */
        post: operations["create_cast"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/detach": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * The page of a stream was closed or reloaded: the stream stays for a short while, for the same
         *     user to come back to it (docs/specs/streaming.md §29). Asking for the stream again takes this
         *     back; so does anything else the owner requests of it. Leaving by navigation is `DELETE`.
         */
        post: operations["detach_stream"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/download": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The media file itself, unpacked but not converted (docs/specs/streaming.md §20). */
        get: operations["download_video"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/files": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The files of the release, or 409 until it has been read. */
        get: operations["list_files"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/files/{n}/download": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * A file of the release as it was posted, played or not. Always an attachment: nothing posted
         *     runs as a page here.
         */
        get: operations["download_file"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/files/{n}/epub": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The title, authors and chapters of a book of the release. */
        get: operations["file_epub"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/files/{n}/epub/chapters/{c}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** One chapter of a book, as blocks of text. */
        get: operations["file_epub_chapter"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/files/{n}/epub/resources/{r}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** A picture of a book. */
        get: operations["file_epub_resource"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/files/{n}/image": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** A picture of the release. */
        get: operations["file_image"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/files/{n}/play": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Starts playing a video of the list. */
        post: operations["play_file"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/index.m3u8": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The HLS media playlist for an audio track. */
        get: operations["media_playlist"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/init.mp4": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The initialization segment for an audio track. */
        get: operations["init_segment"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/master.m3u8": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The HLS master playlist. */
        get: operations["master_playlist"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/moments": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The caller's moments in the video that plays, in playing order. Empty for a release that is not
         *     in the NZB library.
         */
        get: operations["stream_moments"];
        put?: never;
        /**
         * Saves a moment of the video that plays. Its release must be in the NZB library, so that there is
         *     something to come back to.
         */
        post: operations["add_moment"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/password": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Prepares an encrypted release again with a typed password. */
        post: operations["unlock_stream"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/pictures/{k}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Image subtitle track `k` (PGS, VobSub) around a time, as placed pictures
         *     (docs/specs/streaming.md §25).
         */
        get: operations["image_subtitles"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/preview/{file}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The picture a segment starts with, for the preview over the seek bar (docs/specs/streaming.md
         *     §44): `<n>.m4s`, a media segment of that one keyframe and no sound, to decode after
         *     `init.mp4` without `audio`. Read beside the film: it does not move the read-ahead and waits
         *     behind the film's own reads. 404 where `ready.previews` is false.
         */
        get: operations["seek_preview"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/save": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Saves the NZB of a running stream. Saving the same NZB again answers with its entry. */
        post: operations["save_nzb"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/saved-subtitles": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The subtitle files saved with the library entry that holds this stream's NZB, converted. */
        get: operations["saved"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/saved-subtitles/{sid}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /** Removes one saved subtitle file from the entry that holds this stream's NZB. */
        delete: operations["forget"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/seg/{file}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** A media segment, built when asked for. `file` is `<n>.m4s`. */
        get: operations["media_segment"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/subs/{file}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** A subtitle track: `<k>.m3u8` (its playlist) or `<k>-<n>.vtt` (the WebVTT document of segment `n`). */
        get: operations["subtitles"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stream/{id}/subtitle-file": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Converts a subtitle file for the page and, when asked, keeps it with the library entry. */
        post: operations["upload"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/stuck": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * Why findings are still open, by cause, and the titles behind one cause. Each finding has one
         *     cause, the first that applies; ignored ones are left out.
         */
        get: operations["stuck"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/system/certificate": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["certificate"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/system/certificate/download": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The local CA as a file a phone's certificate installer takes. Public by nature, but like the
         *     rest of the API it answers only to someone signed in.
         */
        get: operations["certificate_download"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/system/integrity": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * `POST /system/integrity`: check the database now. The check reads the whole file, so it runs
         *     in the background; the result shows in the status.
         */
        post: operations["run_integrity"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/system/jobs/{id}/run": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * `POST /system/jobs/{id}/run`: start a job now. Only jobs that are safe to start by hand
         *     (`can_run` in the list): they cannot lose data and a job already running is not started twice.
         */
        post: operations["run_job"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/system/problems": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** `GET /system/problems`: everything wrong right now. */
        get: operations["problems"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/system/status": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["status"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/system/storage": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** What each kind of data takes, its limit and what happens at the limit (Settings → Database). */
        get: operations["storage"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/targets": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_targets"];
        put?: never;
        post: operations["create_target"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/targets/export": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Targets as a preset file, to save and pass on. */
        get: operations["export_targets"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/targets/import": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /**
         * Takes a preset file in: every target is checked as a saved one is, then all are created, under
         *     a free name where the file's is taken. Nothing is assigned to an instance.
         */
        post: operations["import_targets"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/targets/preview": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        /** Dry-run a target definition against the library. Writes nothing. */
        post: operations["preview_target"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/targets/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_target"];
        put: operations["update_target"];
        post?: never;
        delete: operations["delete_target"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_titles"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/languages": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The languages titles can be kept in (instance setting `titles_languages`), by name. */
        get: operations["title_languages"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/match": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["match_release"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/refresh": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["refresh_titles"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/renames": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["title_renames"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/sources": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["title_sources"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/stats": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["title_stats"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/yield": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** What the extra searches of language titles brought, per link and title source. */
        get: operations["title_yield"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/yield/settings": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /** Change the switches on the extra searches. */
        put: operations["put_title_yield_settings"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_title"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/{id}/aliases": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["add_alias"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/titles/{id}/aliases/{alias_id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        delete: operations["remove_alias"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/usenet/guide": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["guide"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/usenet/providers": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_providers"];
        put?: never;
        post: operations["create_provider"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/usenet/providers/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        delete: operations["delete_provider"];
        options?: never;
        head?: never;
        patch: operations["update_provider"];
        trace?: never;
    };
    "/api/v1/usenet/providers/{id}/quota": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /**
         * Sets how much data the account allows per period (docs/specs/streaming.md §37). Near the cap the
         *     provider stops being a primary; at it, it is not asked until the period ends.
         */
        put: operations["set_quota"];
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/usenet/providers/{id}/test": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post: operations["test_provider"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/usenet/settings": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["get_settings"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch: operations["patch_settings"];
        trace?: never;
    };
    "/api/v1/usenet/status": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** Running and ended streams and the provider pools, without names or error texts. */
        get: operations["usenet_status"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/users": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get: operations["list_users"];
        put?: never;
        post: operations["create_user"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/users/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /**
         * Delete a user with their sessions and two-factor data. Not yourself, and never the last admin.
         *     API keys belong to no user, so they stay.
         */
        delete: operations["delete_user"];
        options?: never;
        head?: never;
        /** Rename a user, reset their password, or change their role. */
        patch: operations["update_user"];
        trace?: never;
    };
    "/api/v1/users/{id}/passkeys": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /** Remove every passkey of a user (for an admin, when a device was lost or stolen). */
        delete: operations["reset_user_passkeys"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/users/{id}/two-factor": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        put?: never;
        post?: never;
        /** Turn off a user's two-factor sign-in (the way back for someone who lost their codes). */
        delete: operations["reset_user_two_factor"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/views": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /** The caller's saved views, by name. */
        get: operations["list_views"];
        put?: never;
        /** Save a Findings filter under a name, for the caller alone. */
        post: operations["create_view"];
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/views/{id}": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        get?: never;
        /** Replace one of the caller's views. */
        put: operations["update_view"];
        post?: never;
        delete: operations["delete_view"];
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/watch/continue": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The saved NZBs this principal stopped part way through, newest first, at most eight: the data of
         *     the Continue watching row on the dashboard. Empty when there is nothing to continue.
         */
        get: operations["continue_watching"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
    "/api/v1/watch/progress": {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        /**
         * The latest position in each library entry this principal has watched, newest first: the data of
         *     the Continue watching row and the watched marks in the library. It names nothing.
         */
        get: operations["library_progress"];
        put?: never;
        post?: never;
        delete?: never;
        options?: never;
        head?: never;
        patch?: never;
        trace?: never;
    };
}
export type webhooks = Record<string, never>;
export interface components {
    schemas: {
        /** @enum {string} */
        Action: "propose" | "add";
        /** @description An import or removal predatarr proposed or ran. */
        ActionOut: {
            /** @description `import` or `remove`. */
            action: string;
            /** Format: int64 */
            created_at: number;
            /**
             * @description The evidence: the *arr's status and messages, and for each file in the
             *     download its quality, languages, and the verdict.
             */
            detail: Record<string, never>;
            /** @description Why it failed or expired (a short code). */
            error?: string | null;
            /** Format: int64 */
            finished_at?: number | null;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            /** @description The library items an import fills or replaces. */
            item_ids: number[];
            /** @description The *arr queue entries of the download. */
            queue_ids: number[];
            /** @description `better_download`, `failed`, `stalled`, `unimportable` or `not_upgrade`. */
            reason: string;
            /** @description proposed, approved, executing, done, failed, dismissed or expired. */
            state: string;
            title: string;
            /** @description `auto` (predatarr decided) or `manual` (a person approved it). */
            trigger: string;
            /** Format: int64 */
            updated_at: number;
        };
        ActionResult: {
            /** Format: int64 */
            affected: number;
        };
        /** @enum {string} */
        AddSeriesType: "standard" | "anime" | "daily";
        /**
         * @description AniList `MediaStatus` (version 2).
         * @enum {string}
         */
        AiringStatus: "NOT_YET_RELEASED" | "RELEASING" | "FINISHED" | "CANCELLED" | "HIATUS" | "OTHER";
        AliasIn: {
            title: string;
        };
        AliasOut: {
            /** @description A block the user set: this title is not used, whichever source has it. */
            blocked: boolean;
            /** Format: int64 */
            id: number;
            region?: string | null;
            /** @description `official`, `alternative` or `original`. */
            role: string;
            /** @description `arr`, `imdb`, `wikidata` or `manual`. */
            source: string;
            title: string;
        };
        Alternative: {
            audio?: components["schemas"]["AudioRule"] | null;
            subtitles?: components["schemas"]["SubtitleRule"] | null;
        };
        AlternativeTrace: {
            clauses: components["schemas"]["ClauseTrace"][];
            result: components["schemas"]["Tri"];
        };
        AnotherIn: {
            /**
             * Format: int32
             * @description The row of that search that is playing or failed.
             */
            row: number;
            /** @description The search the stream was started from (`POST /search`). */
            search: string;
            /** @description Rows already tried for this film or episode; their copies are skipped too. */
            tried?: number[];
        };
        AnotherOut: {
            /**
             * Format: int32
             * @description The row of the search it plays.
             */
            row: number;
            /** @description The new stream; the old one is stopped. */
            stream: components["schemas"]["StreamInfo"];
        };
        /** @description One source's answer: a TVDB series and, if known, the season. */
        Answer: {
            /** Format: int64 */
            season?: number | null;
            /** Format: int64 */
            tvdb_id: number;
        };
        /** @description Answers predatarr gave Radarr and Sonarr, by where they came from. */
        AnswerCountsOut: {
            /** Format: int64 */
            answers: number;
            /** @description The same for answers from the cache, and for those that waited for the indexer. */
            cached_latency: components["schemas"]["LatencyOut"];
            /** Format: int64 */
            coalesced: number;
            /**
             * Format: int64
             * @description An error (the indexer failed or was backing off, with nothing cached).
             */
            errors: number;
            /** Format: int64 */
            extras: number;
            /** Format: int64 */
            filtered: number;
            /**
             * Format: int64
             * @description From the cache.
             */
            hits: number;
            /** @description predatarr's answer time, from the request arriving to the answer leaving, every answer. */
            latency: components["schemas"]["LatencyOut"];
            /**
             * Format: int64
             * @description From the indexer, and from a call another request had already started.
             */
            misses: number;
            /**
             * Format: int64
             * @description Releases sent back, removed by the release filter, and extra title searches made.
             */
            releases: number;
            /**
             * Format: int64
             * @description An older copy, because the indexer failed.
             */
            stale: number;
            upstream_latency: components["schemas"]["LatencyOut"];
        };
        /** @description One instance or indexer. */
        AnswerGroupOut: components["schemas"]["AnswerCountsOut"] & {
            /** Format: int64 */
            id: number;
            name: string;
        };
        AnswerHourOut: {
            /**
             * Format: int64
             * @description Answer times of every answer that hour, and of the cache's and the indexer's answers.
             */
            avg_ms?: number | null;
            /** Format: int64 */
            cached_avg_ms?: number | null;
            /** Format: int64 */
            coalesced: number;
            /** @description The UTC hour, `YYYY-MM-DDTHH`. */
            date: string;
            /** Format: int64 */
            errors: number;
            /** Format: int64 */
            hits: number;
            /** Format: int64 */
            misses: number;
            /** Format: int64 */
            p95_ms?: number | null;
            /** Format: int64 */
            stale: number;
            /** Format: int64 */
            upstream_avg_ms?: number | null;
        };
        AnswerKindOut: components["schemas"]["AnswerCountsOut"] & {
            /** @description `caps`, `rss` or `search`. */
            kind: string;
        };
        AnswerOriginOut: {
            /** Format: int64 */
            answers: number;
            latency: components["schemas"]["LatencyOut"];
            /** @description `hit`, `miss`, `coalesced`, `stale` or `error`. */
            origin: string;
        };
        AnswersOut: {
            by_indexer: components["schemas"]["AnswerGroupOut"][];
            /** @description Instances and indexers with answers in the range, most answers first. */
            by_instance: components["schemas"]["AnswerGroupOut"][];
            by_kind: components["schemas"]["AnswerKindOut"][];
            /** @description Only origins that occurred, in the order hit, miss, coalesced, stale, error. */
            by_origin: components["schemas"]["AnswerOriginOut"][];
            /** Format: int64 */
            hours: number;
            /** @description One entry per hour in the range, oldest first, the current hour last. */
            series: components["schemas"]["AnswerHourOut"][];
            totals: components["schemas"]["AnswerCountsOut"];
        };
        ApiKeyInfo: {
            /** Format: int64 */
            created_at: number;
            /** @description True once `expires_at` has passed: the key is refused. */
            expired: boolean;
            /**
             * Format: int64
             * @description When it stops working; `null` for never.
             */
            expires_at?: number | null;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            last_used_at?: number | null;
            name: string;
            /** @description `full` or `read`. */
            scope: string;
        };
        /** @enum {string} */
        ArrKind: "radarr" | "sonarr";
        /** @description What one *arr request got (spec §8.6). */
        ArrRequestOut: {
            /** @description What each indexer asked answered (the request log rows). */
            answers: components["schemas"]["RequestOut"][];
            /** Format: int64 */
            at: number;
            /**
             * Format: int64
             * @description Below a seeder minimum, or without a download link.
             */
            dropped: number;
            /** @description `torrent` or `usenet` (the combined entries), or the id of the indexer whose own entry it was. */
            entry: string;
            entry_name: string;
            /** Format: int64 */
            filtered: number;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            /** @description `caps`, `rss` or `search`. */
            kind: string;
            /** Format: int64 */
            ms: number;
            /** @description Why nothing was asked: `later_page` (a search comes whole on its first page). */
            note?: string | null;
            /** @description The request as the *arr sent it, validated (`t=movie&cat=2000&imdbid=…`); never a key. */
            query: string;
            /** Format: int64 */
            received: number;
            /** @description Every release, in the order the indexers brought them; at most 500. */
            releases: components["schemas"]["ReleaseOut"][];
            /** Format: int64 */
            renamed: number;
            /** Format: int64 */
            sent: number;
            skipped: components["schemas"]["SkippedOut"][];
            /** @description More releases came back than are kept; the counts cover all of them. */
            truncated: boolean;
        };
        /**
         * @description Whether predatarr manages a setting in the *arr (docs/specs/arr-settings.md §2).
         * @enum {string}
         */
        ArrWriteMode: "off" | "propose" | "auto";
        Assignments: {
            /**
             * Format: int64
             * @description Target for items no override and no type default matches; `null` excludes them.
             */
            default_target_id?: number | null;
            /**
             * @description Checked in order; the first tag the item carries wins. An override limited to a series type
             *     only applies to series of that type.
             */
            overrides: components["schemas"]["TagRule"][];
            /**
             * @description Sonarr: the target of one series type (standard, daily, anime) when no override matches,
             *     before the default. A type not listed uses the default.
             */
            type_defaults?: components["schemas"]["TypeDefault"][];
        };
        AudioLanguageIn: {
            /** @description A language code (`deu`, `ja`, `German`…), or `null` to go back to what the files say. */
            language?: string | null;
            scope: components["schemas"]["AudioScopeName"];
        };
        AudioLanguageOut: {
            /** @description Files whose untagged audio got another language. */
            files: number;
        };
        /** @description What a person set for an item's untagged audio, as `GET /items/{id}` shows it. */
        AudioLanguageState: {
            /** @description The episode's season's own, over the series'. */
            season?: string | null;
            title?: string | null;
            /** @description The file has audio that names no language, so setting one matters. */
            untagged: boolean;
        };
        AudioRule: {
            all_of?: string[] | null;
            any_of?: string[] | null;
        };
        /** @enum {string} */
        AudioScopeName: "title" | "season";
        AuditEntry: {
            action: string;
            actor: string;
            /** Format: int64 */
            at: number;
            detail: Record<string, never>;
            /** Format: int64 */
            id: number;
            target?: string | null;
        };
        /** @description A language the user set for a title's or season's untagged audio. */
        BackupAudio: {
            /** Format: int64 */
            arr_id: number;
            /** @description `movie` or `series`. */
            kind: string;
            lang: string;
            /**
             * Format: int64
             * @description Absent: the whole title.
             */
            season?: number | null;
        };
        BackupCache: {
            /**
             * Format: int64
             * @description Minutes, or `null` for no maximum age.
             */
            max_age_minutes?: number | null;
        };
        /** @description A notification channel without its address, token, password or recipients. */
        BackupChannel: {
            enabled: boolean;
            events: components["schemas"]["Kind"][];
            kind: string;
            /** @description Restore matches an existing channel by this name and kind, and sets its events and switch. */
            name: string;
        };
        /** @description A key for another tool, without the key. */
        BackupClient: {
            /** @description Category ids; empty = every category. */
            categories: number[];
            enabled: boolean;
            /** Format: int64 */
            grabs_per_day?: number | null;
            /** @description Names of the indexers it may use; empty = every enabled one. */
            indexers: string[];
            /** Format: int64 */
            min_seeders: number;
            /** @description Restore matches an existing client by this name (case-insensitive). */
            name: string;
            /**
             * Format: int64
             * @description Searches per UTC day; absent in backups made before it existed.
             */
            queries_per_day?: number | null;
            /** Format: int64 */
            requests_per_minute: number;
        };
        /** @description A download client without its address and key (docs/specs/nzb-library.md, "Sending a release on"). */
        BackupDownloadClient: {
            category?: string | null;
            enabled: boolean;
            kind: string;
            /** @description Restore matches an existing client by this name and kind, and sets its category and switch. */
            name: string;
        };
        /** @description An indexer without its API key and outbound proxy. */
        BackupIndexer: {
            /** @description The last day the paid account works (`YYYY-MM-DD`). Absent keeps the date set here. */
            account_ends_on?: string | null;
            allow_http: boolean;
            api_path: string;
            /** @description Informational. Restore never changes the URL or the API key. */
            base_url: string;
            /**
             * Format: int64
             * @description Longest age of a served cached answer, minutes; absent (in older backups too) = the usual.
             */
            cache_max_age_minutes?: number | null;
            enabled: boolean;
            /** Format: int64 */
            grabs_per_day?: number | null;
            grabs_unit?: string | null;
            /** @description Whether predatarr names itself Sonarr to it. Absent (older backups) keeps what is set here. */
            identify_as_sonarr?: boolean | null;
            /** @description Searched by title because it ignores ids; absent (in older backups too) = no. */
            ignores_ids?: boolean;
            links: components["schemas"]["BackupLink"][];
            /** Format: int64 */
            max_concurrent: number;
            /** Format: int64 */
            min_interval_ms: number;
            /** @description What MULTi in a release name means there. Absent (older backups) keeps what is set here. */
            multi_languages?: string[] | null;
            /** @description Restore matches an existing indexer by this name (case-insensitive). */
            name: string;
            /** Format: int64 */
            priority: number;
            protocol: components["schemas"]["Protocol"];
            /** Format: int64 */
            queries_per_day?: number | null;
            /**
             * @description What the daily query and grab limits count over: `day`, `rolling` or `hour`. Absent (older
             *     backups) keeps what is set here.
             */
            queries_unit?: string | null;
            /**
             * Format: int64
             * @description Minutes between RSS prefetches; absent (in older backups too) = off.
             */
            rss_prefetch_minutes?: number | null;
            /** Format: int64 */
            timeout_s: number;
            /** @description Whether the limits the indexer reports in its caps apply. */
            use_reported_limits?: boolean | null;
        };
        BackupInstance: {
            /** @description Languages the user set for untagged audio, per title or season. */
            audio_languages?: components["schemas"]["BackupAudio"][];
            /** @description Informational. Restore never changes the URL or the API key. */
            base_url: string;
            /** @description Target name for items no override matches; `null` excludes them. */
            default_target?: string | null;
            indexer_sync?: components["schemas"]["BackupSync"] | null;
            kind: components["schemas"]["ArrKind"];
            /** @description Restore matches an existing instance by this name (case-insensitive). */
            name: string;
            /** @description Original languages the user set per title. */
            original_languages?: components["schemas"]["BackupOriginal"][];
            overrides: components["schemas"]["BackupOverride"][];
            /** @description Series the user ignored as a whole (Sonarr). */
            series_ignores?: components["schemas"]["BackupSeriesIgnore"][];
            settings: components["schemas"]["InstanceSettings"];
            /** @description Targets for one series type, after the overrides and before the default (Sonarr). */
            type_defaults?: components["schemas"]["BackupTypeDefault"][];
        };
        /** @description One instance's use of an indexer. */
        BackupLink: {
            categories: number[];
            enable_auto: boolean;
            enable_interactive: boolean;
            enable_rss: boolean;
            enabled: boolean;
            /** @description Matched by name and kind. */
            instance: string;
            instance_kind: components["schemas"]["ArrKind"];
            /** Format: int64 */
            min_seeders: number;
            /** Format: int64 */
            priority?: number | null;
            tags?: string[];
            /** @description Older backups have no such field: on, as every link was then. */
            titles_expand?: boolean;
        };
        /** @description An original language the user set for a title. */
        BackupOriginal: {
            /** Format: int64 */
            arr_id: number;
            /** @description `movie` or `series`. */
            kind: string;
            lang: string;
        };
        BackupOverride: {
            series_type?: components["schemas"]["SeriesType"] | null;
            /** Format: int64 */
            tag_id: number;
            /** @description Target name; `null` excludes items with this tag. */
            target?: string | null;
        };
        /** @description A Usenet provider without its password and CA. */
        BackupProvider: {
            /** @description The last day the paid account works (`YYYY-MM-DD`). Absent keeps the date set here. */
            account_ends_on?: string | null;
            enabled: boolean;
            host: string;
            /** Format: int64 */
            max_connections: number;
            /** @description Restore matches an existing provider by this name. */
            name: string;
            /** Format: int64 */
            pipeline_depth: number;
            /** Format: int64 */
            port: number;
            /**
             * Format: int64
             * @description 0 = primary, 1 = backup.
             */
            priority: number;
            /**
             * Format: int64
             * @description Days of the quota's period.
             */
            quota_days?: number | null;
            /**
             * Format: int64
             * @description Gigabytes per period, 0 = no quota; absent (older backups) keeps the quota here.
             */
            quota_gb?: number | null;
            /**
             * Format: int64
             * @description Days of posts the provider keeps, 0 = not stated.
             */
            retention_days?: number | null;
            username: string;
        };
        BackupRule: {
            definition: components["schemas"]["RuleDef"];
            /** Format: int64 */
            position: number;
        };
        /** @description A series the user ignored as a whole. */
        BackupSeriesIgnore: {
            reason?: string | null;
            /** Format: int64 */
            series_arr_id: number;
            /**
             * Format: int64
             * @description Unix seconds; absent = for good.
             */
            until?: number | null;
        };
        BackupStreamSettings: {
            cast_http?: boolean | null;
            convert_video: boolean;
            /**
             * Format: int64
             * @description Megabits per second, 0 = no cap.
             */
            download_limit_mbps?: number | null;
            /** @description The settings below are absent in older backups: what is set here stays. */
            grab_check?: boolean | null;
            /** Format: int64 */
            library_check_days?: number | null;
            /** Format: int64 */
            serve_limit_mbps?: number | null;
            /** Format: int64 */
            stream_detach_s?: number | null;
            /** Format: int64 */
            stream_idle_s?: number | null;
            /** Format: int64 */
            stream_per_user?: number | null;
            /** Format: int64 */
            stream_total?: number | null;
        };
        BackupSync: {
            /** Format: int64 */
            drift_check_hours: number;
            level: components["schemas"]["SyncLevel"];
            proxy_url?: string | null;
            purge_before_hunt: boolean;
        };
        BackupTarget: {
            definition: components["schemas"]["TargetDef"];
        };
        /** @description A title alias or block the user set, with the library item it belongs to. */
        BackupTitleAlias: {
            alias: string;
            /** @description A block: this title is not used for the item, whatever source has it. */
            blocked: boolean;
            /** Format: int64 */
            imdb_id?: number | null;
            /** @description Matched by name and kind. */
            instance: string;
            instance_kind: components["schemas"]["ArrKind"];
            /** @description The item's title in the *arr, used when no id matches. */
            item_title: string;
            /** @description `movie` or `series`. */
            media_kind: string;
            /** Format: int64 */
            tmdb_id?: number | null;
            /** Format: int64 */
            tvdb_id?: number | null;
        };
        BackupTypeDefault: {
            series_type: components["schemas"]["SeriesType"];
            /** @description Target name; `null` excludes series of this type. */
            target?: string | null;
        };
        /** @description The switches on the extra searches of language titles. */
        BackupYield: {
            /** Format: int64 */
            min_grabs: number;
            /** Format: int64 */
            min_queries: number;
            off_sources: string[];
            trim: boolean;
            /** Format: int64 */
            window_days: number;
        };
        BazarrOut: {
            allow_http: boolean;
            /** @description The API key itself is never returned. */
            api_key_set: boolean;
            base_url?: string | null;
            configured: boolean;
            /** @description Error code of the last failed request to Bazarr, if it failed. */
            last_error?: string | null;
            /**
             * Format: int64
             * @description When a request to Bazarr last succeeded (Unix seconds).
             */
            last_ok_at?: number | null;
            version?: string | null;
        };
        BazarrPut: {
            allow_http?: boolean;
            /** @description Write-only. Required for a new connection and whenever the URL changes. */
            api_key?: string | null;
            base_url: string;
        };
        BazarrTest: {
            allow_http?: boolean;
            /** @description Omit to test with the stored key (same URL only). */
            api_key?: string | null;
            base_url: string;
        };
        BazarrTestResult: {
            code?: string | null;
            message?: string | null;
            ok: boolean;
            version?: string | null;
        };
        /** @description A group left out for the title after the loop (indexer-proxy spec §5.10). */
        BlockedGroup: {
            /**
             * Format: int64
             * @description Unix seconds: when the group is let through again.
             */
            expires_at: number;
            /** Format: int64 */
            id: number;
            release_group: string;
        };
        /** @enum {string} */
        BulkAction: "enable" | "disable" | "delete" | "edit" | "link_all";
        BulkChecks: {
            /** @description 1–20 item ids. */
            item_ids: number[];
        };
        BulkChecksResult: {
            /**
             * Format: int64
             * @description Left out: a recent result for the current file already exists.
             */
            fresh: number;
            /**
             * Format: int64
             * @description Left out: nothing to fix, no target, or its instance is paused.
             */
            ineligible: number;
            /**
             * Format: int64
             * @description Left out: the instance is checking something else, or the search limits are used up.
             */
            refused: number;
            /**
             * Format: int64
             * @description Checks started or waiting their turn; each costs one search unit.
             */
            started: number;
        };
        /** @description The fields a bulk edit can set; absent ones stay. Same ranges as an indexer's own form. */
        BulkEdit: {
            /** Format: int64 */
            grabs_per_day?: number | null;
            /** Format: int64 */
            max_concurrent?: number | null;
            /** Format: int64 */
            min_interval_ms?: number | null;
            /** Format: int64 */
            priority?: number | null;
            /**
             * Format: int64
             * @description A number sets it, `null` removes the limit, absent keeps it.
             */
            queries_per_day?: number | null;
            /** Format: int64 */
            timeout_s?: number | null;
        };
        CacheOut: {
            /** Format: int64 */
            bytes: number;
            /** Format: int64 */
            entries: number;
            /**
             * Format: int64
             * @description Times a cached answer was served, over the entries that exist now.
             */
            hits: number;
            /**
             * Format: int64
             * @description Cached answers older than this are deleted; `null` = each kind's own freshness only.
             */
            max_age_minutes?: number | null;
            /** Format: int64 */
            max_bytes: number;
        };
        CacheSettingsIn: {
            /**
             * Format: int64
             * @description 1–43200 minutes, or `null` for no maximum age.
             */
            max_age_minutes?: number | null;
        };
        CacheSettingsOut: {
            /** Format: int64 */
            max_age_minutes?: number | null;
            /**
             * Format: int64
             * @description Cached answers deleted because they were already older than the new maximum age.
             */
            removed: number;
        };
        CandidateDetail: components["schemas"]["CandidateOut"] & {
            evidence: components["schemas"]["Evidence"];
            prequels: number[];
            synonyms: string[];
            trace: components["schemas"]["TraceLine"][];
        };
        CandidateOut: {
            /** Format: int64 */
            anilist_id: number;
            catalog: components["schemas"]["Catalog"];
            country?: string | null;
            decision?: components["schemas"]["DecisionOut"] | null;
            /** Format: int32 */
            episodes?: number | null;
            format: components["schemas"]["Format"];
            genres: string[];
            /** @description `GET …/cover` serves it. */
            has_cover: boolean;
            is_sequel: boolean;
            language?: string | null;
            /** Format: int64 */
            mal_id?: number | null;
            mapping?: components["schemas"]["MappingOut"] | null;
            origin?: string | null;
            /** Format: int32 */
            popularity: number;
            /** @description AniList page. */
            site_url?: string | null;
            source: components["schemas"]["Source"];
            start: components["schemas"]["PartialDate"];
            status: components["schemas"]["AiringStatus"];
            studios: string[];
            /** @description Non-adult tags only. */
            tags: components["schemas"]["TagRank"][];
            title: string;
            titles: components["schemas"]["Titles"];
        };
        CandidatePage: {
            items: components["schemas"]["CandidateOut"][];
            next_cursor?: string | null;
        };
        CapsOut: {
            categories: components["schemas"]["CategoryOut"][];
            /** @description `search`, `tv-search`, `movie-search`, ... */
            modes: string[];
        };
        CastIn: {
            /** @description The audio track to cast, as in `master.m3u8?audio=`; absent = video only. */
            audio?: number | null;
        };
        CastLink: {
            /** Format: int64 */
            expires_at: number;
            /**
             * @description The same over plain http, when Settings allow casting in the clear: what a TV on the local
             *     network can use when the certificate is predatarr's own.
             */
            http_url?: string | null;
            /**
             * @description The master playlist over https, on the address this page was opened at (or
             *     `PREDATARR_PUBLIC_ORIGIN`). A TV accepts it only if it trusts the certificate.
             */
            url: string;
        };
        /**
         * @description What a candidate or rule is about. Each has its own sources and its own vocabulary.
         * @enum {string}
         */
        Catalog: "anime" | "series" | "movies";
        CategoryOut: {
            /** Format: int32 */
            id: number;
            name: string;
            subs: components["schemas"]["SubCategoryOut"][];
        };
        ChanceOut: {
            /**
             * Format: double
             * @description The instance's average.
             */
            average: number;
            /** @description Less than half the average: such items share `long_shot_share` percent of a day's searches. */
            long_shot: boolean;
            /**
             * Format: double
             * @description Share of searches expected to fix it, 0 – 1.
             */
            per_search: number;
        };
        ChannelIn: {
            /** @description Allow an `http://` address (a server on your own network). Off: https only. */
            allow_http?: boolean;
            config?: components["schemas"]["Config"] | null;
            enabled?: boolean;
            /** @description What it is told about; each kind at most once. */
            events: components["schemas"]["Kind"][];
            name: string;
            /**
             * Format: int64
             * @description A saved proxy to send through. If it cannot be used, nothing is sent.
             */
            proxy_id?: number | null;
        };
        ChannelOut: {
            allow_http: boolean;
            /** Format: int64 */
            created_at: number;
            enabled: boolean;
            events: components["schemas"]["Kind"][];
            /** Format: int64 */
            id: number;
            /** @description `ntfy`, `webhook` or `email`. */
            kind: string;
            /** @description The last send's failure code, until one goes through. */
            last_error?: string | null;
            /** Format: int64 */
            last_error_at?: number | null;
            /** Format: int64 */
            last_sent_at?: number | null;
            name: string;
            /** Format: int64 */
            proxy_id?: number | null;
            /** @description The server it sends to, without a topic, path, token or address. */
            summary: string;
            /** Format: int64 */
            updated_at: number;
        };
        CheckStarted: {
            /** Format: int64 */
            item_id: number;
        };
        /** @enum {string} */
        CheckVerdict: "fixable" | "rejected" | "nothing_better" | "no_releases" | "unverifiable";
        /** @description Files and downloads per verdict for one key (a marker, group, indexer or quality pair). */
        ClaimCount: {
            /** Format: int64 */
            agrees: number;
            /** Format: int64 */
            differs: number;
            /**
             * Format: int64
             * @description Distinct downloads among them.
             */
            downloads: number;
            /**
             * Format: int64
             * @description Listed files with this key.
             */
            files: number;
            /** Format: int64 */
            higher: number;
            key: string;
            /**
             * Format: int64
             * @description The file is below the resolution the name claimed: the case a filter rule would target.
             */
            lower: number;
        };
        /** @description What a listed file's release name claimed, against what the *arr read from the file. */
        ClaimOut: {
            /** @description not_upgrade, matched_by_id or other. */
            arr_block?: string | null;
            /**
             * Format: int64
             * @description The *arr's movie or episode id.
             */
            arr_item_id?: number | null;
            /** @description The *arr's parse of the release name at grab time. */
            claimed_quality: string;
            /** Format: int64 */
            claimed_resolution: number;
            claimed_source: string;
            download_id: string;
            file_name: string;
            /** @description The *arr's reading of the downloaded file. */
            file_quality: string;
            /** Format: int64 */
            file_resolution: number;
            file_source: string;
            /** Format: int64 */
            first_seen_at: number;
            /** Format: int64 */
            id: number;
            indexer?: string | null;
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            /** @description `movie` or `episode`. */
            item_kind: string;
            /** Format: int64 */
            last_seen_at: number;
            /** @description The release name's technical words, as the summary counts them. */
            markers: string[];
            /** @description predatarr's own release-filter parse of the title; none where it is not sure. */
            parsed_quality?: string | null;
            protocol?: string | null;
            /** @description The *arr's reasons for not importing the file. */
            rejections: string[];
            release_group?: string | null;
            /** @description The release the *arr grabbed. */
            release_title: string;
            /**
             * Format: int64
             * @description Scans that listed the file.
             */
            seen_count: number;
            /** @description agrees, lower (file below the claimed resolution), higher or differs. */
            verdict: string;
        };
        /** @description What the stored claims say, grouped the ways a filter rule could key on. */
        ClaimSummary: {
            groups: components["schemas"]["ClaimCount"][];
            indexers: components["schemas"]["ClaimCount"][];
            /** @description Release-name markers (see `markers`), most `lower` first. */
            markers: components["schemas"]["ClaimCount"][];
            /** @description `claimed → file` qualities, e.g. `HDTV-720p → SDTV`. */
            pairs: components["schemas"]["ClaimCount"][];
            /**
             * @description Where predatarr's own parse of the release title disagrees with the *arr's grab-time
             *     parse (`parsed → claimed`): its parser, not the name, would be wrong there.
             */
            parser_disagrees: components["schemas"]["ClaimCount"][];
            total: components["schemas"]["ClaimCount"];
        };
        ClaimSummaryOut: components["schemas"]["ClaimSummary"] & {
            /** Format: int64 */
            days: number;
            /** @description Files summarized (at most 50,000, the newest). */
            files: number;
        };
        ClauseTrace: {
            /** @description `audio` or `subtitles`. */
            clause: string;
            langs: components["schemas"]["LangTrace"][];
            /** @description `any_of` or `all_of`. */
            mode: string;
            result: components["schemas"]["Tri"];
        };
        /** @description A new key, shown once. */
        ClientCreated: {
            client: components["schemas"]["ClientOut"];
            /** @description Enter it as the API key in the tool. It cannot be read again. */
            key: string;
        };
        ClientIn: {
            /** @description Up to 64 category ids. */
            categories?: number[];
            enabled?: boolean;
            /**
             * Format: int64
             * @description 1–1000000 release downloads per UTC day; omit for none.
             */
            grabs_per_day?: number | null;
            /** @description Up to 200 indexer ids; every one must exist. Empty = every enabled indexer. */
            indexer_ids?: number[];
            /**
             * Format: int64
             * @description 0–1000.
             */
            min_seeders?: number;
            /** @description 1–64 characters, no control characters, unique. */
            name: string;
            /**
             * Format: int64
             * @description 1–1000000 searches per UTC day; omit for none.
             */
            queries_per_day?: number | null;
            /**
             * Format: int64
             * @description 1–600, default 60.
             */
            requests_per_minute?: number;
        };
        /** @description What the client says about one download of the *arr's queue (`d:<id>` group key). */
        ClientNote: {
            /**
             * Format: int64
             * @description Bytes still to download before it.
             */
            bytes_ahead?: number | null;
            /** @description 1 = next. */
            position?: number | null;
            /**
             * @description `paused` (the client), `disk_full`, `slot_paused` (this download), `queued` (behind
             *     others), `downloading` (first in line), `not_in_client` (the client does not list it), or
             *     `unreachable` (the last reading failed).
             */
            state: string;
        };
        /** @description What a client may do. The key itself is never listed. */
        ClientOut: {
            /** @description Categories it may search; empty = all. */
            categories: number[];
            /** Format: int64 */
            created_at: number;
            /**
             * @description Off, too, once every indexer it was given has been deleted: it then lists none, and switching
             *     it back on with none chosen gives it every enabled indexer.
             */
            enabled: boolean;
            /** Format: int64 */
            grabs_per_day?: number | null;
            /**
             * Format: int64
             * @description Release files it took today (UTC).
             */
            grabs_today: number;
            /** Format: int64 */
            id: number;
            /** @description Indexers it may use; empty = every enabled indexer. Deleted indexers drop out. */
            indexer_ids: number[];
            /** Format: int64 */
            last_used_at?: number | null;
            /**
             * Format: int64
             * @description Torrent releases with fewer seeders are left out.
             */
            min_seeders: number;
            name: string;
            /** @description Path of its URL for indexer `<id>`: `/torznab/client/<this id>/<id>`. */
            path: string;
            /**
             * Format: int64
             * @description Searches per UTC day; `null`: no limit of its own. Either way its searches leave the share
             *     of an indexer's own daily limit that predatarr keeps for Radarr and Sonarr.
             */
            queries_per_day?: number | null;
            /**
             * Format: int64
             * @description Searches it made today (UTC).
             */
            queries_today: number;
            /** Format: int64 */
            requests_per_minute: number;
            /** Format: int64 */
            rotated_at?: number | null;
        };
        /** @description One film of a series. */
        CollectionPart: {
            /** @description The film, with every asked Radarr and whether it has it. `POST /lookup/add` adds it by `tmdb_id`. */
            film: components["schemas"]["LookupTitle"];
            /** @description A Radarr that has it has a file of it. */
            has_file: boolean;
            /** @description In cinemas or released. */
            out: boolean;
            /** @description In the library of an asked Radarr, with or without a file. */
            owned: boolean;
        };
        /** @description How the parts a Radarr has were added: what a missing part is best added with. */
        CollectionPreset: {
            /** Format: int64 */
            instance_id: number;
            minimum_availability?: components["schemas"]["MinimumAvailability"] | null;
            /** @description Radarr adds the missing parts of this series by itself. */
            monitored: boolean;
            /** Format: int64 */
            quality_profile_id?: number | null;
            root_folder?: string | null;
            /** @description Tags every part it has carries: they decide the target. */
            tags: string[];
        };
        CollectionsOut: {
            /** @description How many enabled Radarrs were asked. */
            asked: number;
            collections: components["schemas"]["FilmCollection"][];
            /** @description Missing parts of all of them. */
            missing: number;
            next_offset?: number | null;
            /** @description Radarrs that could not answer; what they last said is used if it is still known. */
            problems: components["schemas"]["LookupProblem"][];
            /** @description Series with a part in the library and one missing. */
            total: number;
        };
        /** @description Where something changed that can move the line. */
        ComplianceMark: {
            /** Format: int64 */
            at: number;
            /** @description The UTC day the mark falls on, as in `days`. */
            date: string;
            /** @description `rule` (a target or its assignment changed) or `version`. */
            kind: string;
            /** @description What changed, safe to show: a target's name, or a version number. */
            label: string;
        };
        ComplianceOut: {
            /** @description The UTC days, oldest first, as `YYYY-MM-DD`. */
            days: string[];
            instances: components["schemas"]["ComplianceSeries"][];
            marks: components["schemas"]["ComplianceMark"][];
            /**
             * @description Per target, from the first day predatarr recorded targets (it did not before). Absent
             *     targets, and days without a count, are `null`.
             */
            targets: components["schemas"]["ComplianceSeries"][];
            total: components["schemas"]["ComplianceSeries"];
        };
        /** @description One day of one series: files that meet their target, are below it, or have no file. */
        CompliancePoint: {
            /** Format: int64 */
            missing: number;
            /** Format: int64 */
            ok: number;
            /** Format: int64 */
            violation: number;
        };
        /** @description A line of the chart: one point per day of the answer, `null` where nothing is known. */
        ComplianceSeries: {
            /**
             * Format: int64
             * @description The instance or target id; absent for the total.
             */
            id?: number | null;
            name: string;
            points: (components["schemas"]["CompliancePoint"] | null)[];
        };
        /** @enum {string} */
        Confidence: "confirmed" | "inferred" | "conflict" | "unmapped";
        /** @description A channel's settings, write-only: the API never returns them. */
        Config: {
            /** @enum {string} */
            kind: "ntfy";
            /** @description An access token for a protected topic. */
            token?: string | null;
            url: string;
        } | {
            /** @enum {string} */
            kind: "webhook";
            /** @description Signs each body: `X-Predatarr-Signature: sha256=<HMAC of "<timestamp>.<body>">`. */
            secret?: string | null;
            url: string;
        } | {
            from: string;
            host: string;
            /** @enum {string} */
            kind: "email";
            password?: string | null;
            /** Format: int32 */
            port: number;
            security: components["schemas"]["SmtpSecurity"];
            to: string[];
            username?: string | null;
        };
        ConfigBackup: {
            cache?: components["schemas"]["BackupCache"] | null;
            /**
             * @description Keys for other tools (docs/specs/indexer-proxy.md §5.11) without the keys: a restore
             *     updates the ones that exist here and lists the others as needing a new key.
             */
            clients?: components["schemas"]["BackupClient"][];
            /** @description Exported for reference; restore leaves rules alone because they point at Sonarr instance ids. */
            discovery_rules?: components["schemas"]["BackupRule"][];
            /** @description The discovery settings object, if any were saved. */
            discovery_settings?: Record<string, never> | null;
            /**
             * @description Download clients (SABnzbd, NZBGet) without their addresses and keys: a restore sets the category
             *     and switch of the ones that exist here and lists the others as skipped.
             */
            download_clients?: components["schemas"]["BackupDownloadClient"][];
            /** Format: int64 */
            exported_at: number;
            /** @description Always `predatarr-config`. */
            format: string;
            indexers?: components["schemas"]["BackupIndexer"][];
            instances: components["schemas"]["BackupInstance"][];
            /** @description Notification channels without their addresses, tokens, passwords and recipients. */
            notify_channels?: components["schemas"]["BackupChannel"][];
            retention?: components["schemas"]["Retention"] | null;
            snapshot_schedule?: components["schemas"]["Schedule"] | null;
            stream_settings?: components["schemas"]["BackupStreamSettings"] | null;
            targets: components["schemas"]["BackupTarget"][];
            /** @description The user's own title aliases and blocks (never the ones a source found). */
            title_aliases?: components["schemas"]["BackupTitleAlias"][];
            title_yield?: components["schemas"]["BackupYield"] | null;
            /** @description Usenet providers without their passwords and CAs (docs/specs/config-transfer.md). */
            usenet_providers?: components["schemas"]["BackupProvider"][];
            /** Format: int32 */
            version: number;
        };
        ConnectionTest: {
            allow_http?: boolean;
            /** @description Omit to test with the stored key of `instance_id` (same URL only). */
            api_key?: string | null;
            base_url: string;
            /** Format: int64 */
            instance_id?: number | null;
            kind: components["schemas"]["ArrKind"];
        };
        /** @description A saved NZB this principal stopped part way through. */
        ContinueItem: {
            /** Format: int64 */
            duration: number;
            /** Format: int64 */
            library_id: number;
            name: string;
            /** @description The poster's version, when the entry has one: pass it as `v` to the poster route. */
            poster_version?: string | null;
            /** Format: int64 */
            seconds: number;
        };
        Count: {
            count: number;
            key: string;
        };
        CreateApiKey: {
            /**
             * Format: int32
             * @description The key stops working after this many days (1–3650). Left out: it never expires. Not for AI keys.
             */
            expires_in_days?: number | null;
            /** @description 1–64 characters, no control characters. */
            name: string;
            /** @description `full` (default) or `read`: a `read` key is refused every method but GET and HEAD. Not for AI keys. */
            scope?: string | null;
        };
        CreateUser: {
            /** @description 12–256 characters. */
            password: string;
            /** @description `admin` unless said otherwise. */
            role?: components["schemas"]["Role"];
            username: string;
        };
        CreatedApiKey: {
            /** Format: int64 */
            created_at: number;
            /** Format: int64 */
            expires_at?: number | null;
            /** Format: int64 */
            id: number;
            /** @description Shown once. Only its hash is stored. */
            key: string;
            name: string;
            scope: string;
        };
        DecideBody: {
            decision: components["schemas"]["EntryDecision"];
        };
        DecisionOut: {
            /** Format: int64 */
            instance_id?: number | null;
            plan?: components["schemas"]["Plan"] | null;
            /**
             * Format: int64
             * @description The Radarr movie an `add_movie` plan created.
             */
            radarr_movie_id?: number | null;
            reason?: string | null;
            /** Format: int64 */
            rule_id?: number | null;
            /** Format: int64 */
            sonarr_series_id?: number | null;
            state: components["schemas"]["State"];
            /** Format: int64 */
            updated_at?: number | null;
            warnings: string[];
        };
        DelayApply: {
            plan_hash: string;
        };
        DelayOut: {
            /** @description `create`, `update` or `none` for predatarr's delay profile. */
            action: string;
            /** @description Why nothing is managed: `no_language_score`. */
            blocked?: string | null;
            /**
             * Format: int64
             * @description The score a release must reach to skip the wait.
             */
            bypass_score?: number | null;
            /** @description What a write changes, readable. */
            changes: string[];
            default_profile: boolean;
            /** @description Untagged items want another language, and the default profile is left to the user. */
            default_uncovered: boolean;
            in_sync: boolean;
            /**
             * Format: int64
             * @description When predatarr last changed the *arr's delay profiles.
             */
            last_applied_at?: number | null;
            /** @description Why the last write failed; gone once one works. An `auto` write has nobody watching. */
            last_error?: string | null;
            /** @description Changes someone made since; left as they are. */
            left: string[];
            /** @description predatarr's profile or edits are in the *arr, whatever the mode: Remove has work to do. */
            managed: boolean;
            /** Format: int32 */
            minutes: number;
            mode: components["schemas"]["ArrWriteMode"];
            plan_hash: string;
            tags: components["schemas"]["DelayTag"][];
        };
        DelayTag: {
            covered: boolean;
            label: string;
            /** @description The target the tag selects. */
            target: string;
            why_not?: string | null;
        };
        /** @description One kind of thing predatarr writes to the *arr. */
        DetachPart: {
            /** @description A fixed code when this part could not be read or taken back; the other parts still run. */
            error?: string | null;
            /** @description What is (or was) removed or put back, in fixed words with counts, entry or field names. */
            items: string[];
            /** @description `indexers`, `webhook`, `formats`, `delay`, `propers` or `extra_files` (Radarr only). */
            part: string;
        };
        DetachReport: {
            /** @description False for a preview. */
            applied: boolean;
            /** Format: int64 */
            instance_id: number;
            /** @description Nothing predatarr wrote was found (parts that failed to read are not counted). */
            nothing: boolean;
            parts: components["schemas"]["DetachPart"][];
        };
        DeviceCertificate: {
            /**
             * @description SHA-256 of the local CA, to compare with what a device shows before trusting it. Null when
             *     this server has no local CA: its certificate comes from a file or a TLS proxy.
             */
            sha256?: string | null;
        };
        /** @enum {string} */
        DiscoveryAction: "approve" | "reject" | "reset" | "map";
        DiscoveryActionResult: {
            affected: number[];
            /** @description Ids whose current state doesn't allow the action. */
            skipped: number[];
        };
        DiscoveryActions: {
            action: components["schemas"]["DiscoveryAction"];
            /** @description 1 – 200 candidate ids. */
            ids: number[];
            /**
             * Format: int64
             * @description `map` of a movie only: the TMDB movie id.
             */
            tmdb_id?: number | null;
            /**
             * Format: int64
             * @description `map` only.
             */
            tvdb_id?: number | null;
            /**
             * Format: int64
             * @description `map` only: 0 – 1000, or null if unknown.
             */
            tvdb_season?: number | null;
        };
        DiscoveryCount: {
            count: number;
            /** @description `match` or a miss code such as `popularity`. */
            key: string;
        };
        DiscoveryPreviewSample: {
            /** Format: int64 */
            anilist_id: number;
            result: string;
            title: string;
        };
        DiscoverySettings: {
            /**
             * Format: int32
             * @description AniList requests per minute (1 – 30; the API currently allows 30).
             * @default 20
             */
            anilist_rpm: number;
            /**
             * @description Run on a schedule. "Run now" works either way.
             * @default false
             */
            discovery_enabled: boolean;
            /**
             * Format: int32
             * @description Seconds between runs (21 600 – 604 800).
             * @default 43200
             */
            fetch_interval: number;
            /**
             * Format: int32
             * @description Days back from today a start date may lie (0 – 60).
             * @default 14
             */
            lookback_days: number;
            /**
             * Format: int32
             * @description Seconds between id-list downloads (86 400 – 2 592 000).
             * @default 604800
             */
            mapping_list_refresh: number;
            /**
             * Format: int32
             * @description Sonarr writes per 24 h, approvals included (1 – 500).
             * @default 25
             */
            max_adds_per_day: number;
            /**
             * Format: int32
             * @description Automatic additions per run (0 – 100; 0 disables auto-add).
             * @default 10
             */
            max_adds_per_run: number;
            /**
             * Format: int32
             * @description AniList pages of 50 per run (1 – 100).
             * @default 20
             */
            max_pages: number;
            /**
             * Format: int32
             * @description Broadcast quarters to look ahead (0 – 4; 0 = the current quarter only).
             * @default 1
             */
            seasons_ahead: number;
            /**
             * Format: int32
             * @description Days after the start date an unmapped show stops being retried (1 – 365).
             * @default 30
             */
            unmapped_give_up_days: number;
        };
        DiscoveryStatus: {
            /** @description Decisions per state. */
            counts: {
                [key: string]: number;
            };
            enabled: boolean;
            last_run?: components["schemas"]["LastRun"] | null;
            lists: components["schemas"]["ListStatus"][];
            /** Format: int32 */
            max_adds_per_day: number;
            /** Format: int64 */
            next_run_at?: number | null;
            running: boolean;
            sources: components["schemas"]["SourcesHealth"];
            /** Format: int64 */
            writes_last_24h: number;
        };
        Disk: {
            /**
             * Format: int64
             * @description Free to this user (not the root-only reserve).
             */
            free_bytes: number;
            /**
             * @description Free space is under [`LOW_FREE_BYTES`] or under the database's own size (a snapshot or a
             *     `VACUUM` writes a second copy).
             */
            low: boolean;
            /** Format: int64 */
            total_bytes: number;
        };
        DownloadClientIn: {
            /** @description Allow an `http://` address (a client on your own network). Off: https only. */
            allow_http?: boolean;
            /** @description The client's address, without `/api`: `https://sab.lan:8090/sabnzbd`. */
            base_url: string;
            /** @description The category the downloads land in; empty for the client's default. */
            category?: string | null;
            enabled?: boolean;
            kind: components["schemas"]["DownloadClientKind"];
            name: string;
            /**
             * Format: int64
             * @description A saved proxy to send through. If it cannot be used, nothing is sent.
             */
            proxy_id?: number | null;
            /**
             * @description Write-only: SABnzbd's API key, or NZBGet's password. Required for a new client and whenever the
             *     address, user name, kind or proxy changes; omit to keep the stored one.
             */
            secret?: string | null;
            /** @description NZBGet's user name (SABnzbd has none). */
            username?: string | null;
        };
        /** @enum {string} */
        DownloadClientKind: "sabnzbd" | "nzbget";
        DownloadClientOut: {
            allow_http: boolean;
            base_url: string;
            category?: string | null;
            /** Format: int64 */
            created_at: number;
            enabled: boolean;
            /** Format: int64 */
            id: number;
            /** @description `sabnzbd` or `nzbget`. */
            kind: string;
            /** @description The last send's failure code, until one goes through. */
            last_error?: string | null;
            /** Format: int64 */
            last_error_at?: number | null;
            /** Format: int64 */
            last_sent_at?: number | null;
            name: string;
            /** Format: int64 */
            proxy_id?: number | null;
            /** Format: int64 */
            updated_at: number;
            /** @description NZBGet's user name. */
            username?: string | null;
        };
        /** @description One language in one scope. */
        DubLanguage: {
            /** @description ISO 639-2/T. */
            lang: string;
            name: string;
            /** @description A release in it, when one was seen for this scope. */
            release?: string | null;
            /** Format: int64 */
            seen_at?: number | null;
            state: components["schemas"]["DubState"];
        };
        DubMark: {
            /** @description `true`: it exists. `false`: it does not. `null`: forget what was said. */
            available?: boolean | null;
            /** @description Any form of a known language. */
            lang: string;
            /**
             * Format: int64
             * @description A season, or `null` for the whole title.
             */
            season?: number | null;
        };
        /**
         * @description What predatarr does with audio upgrades nobody released (docs/specs/dub-availability.md).
         * @enum {string}
         */
        DubMode: "off" | "log" | "on";
        DubReport: {
            /** @description `off`, `log` or `on`: the instance's setting. */
            mode: components["schemas"]["DubMode"];
            /**
             * Format: int32
             * @description Seconds a "none found" lasts after the last search that counted (0 = for ever).
             */
            retry_after: number;
            scopes: components["schemas"]["DubScope"][];
            /**
             * Format: int32
             * @description Days of searches that make a language "none found".
             */
            search_days: number;
        };
        /** @description One season, or the whole title (`season` -1: a movie, or what names no season). */
        DubScope: {
            languages: components["schemas"]["DubLanguage"][];
            /** Format: int64 */
            last_search_at?: number | null;
            /**
             * Format: int64
             * @description Days with a search that worked.
             */
            search_days: number;
            /** Format: int64 */
            season: number;
        };
        /**
         * @description Where a language stands for a scope, first match wins (spec §3).
         * @enum {string}
         */
        DubState: "marked_available" | "marked_none" | "on_disk" | "seen" | "none_found" | "unknown";
        /**
         * @description What a person decides for a download in the queue.
         * @enum {string}
         */
        EntryDecision: "import" | "remove" | "leave" | "count";
        /** @description A download in an *arr queue, as predatarr last saw it. */
        EntryOut: {
            /**
             * @description What the *arr says holds a finished download back: `not_upgrade`,
             *     `matched_by_id` or `other`; none without a message.
             */
            arr_block?: string | null;
            /** @description The *arr's own message lines, newline-separated. */
            arr_message?: string | null;
            /**
             * Format: int64
             * @description When a finished download started waiting for an import.
             */
            blocked_since?: number | null;
            /** Format: int64 */
            bytes_left?: number | null;
            /** @description healthy, failed, stalled or import_wait. */
            class: string;
            client?: components["schemas"]["ClientNote"] | null;
            /** Format: int64 */
            first_seen_at: number;
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            /** Format: int64 */
            last_progress_at: number;
            /** @description A person chose to leave it alone: it does not count toward the hunt's queue gate. */
            left: boolean;
            /**
             * @description It should be moving but made no progress for the instance's warning time
             *     (`queue_no_progress_after`).
             */
            no_progress: boolean;
            /**
             * @description Why predatarr is holding back, if it looked: `waiting`, `no_files`,
             *     `listing_failed`, `rejected_by_arr`, `not_matched`, `no_target`,
             *     `current_meets_target`, `language_unverified`, `no_improvement`…, or why a judged
             *     download got no proposal: `arr_would_upgrade`, `import_off`, `dismissed`.
             */
            note?: string | null;
            /** @description The reason of the open proposal or action for this download, if any. */
            open_action?: string | null;
            /** Format: int64 */
            queue_id: number;
            /** @description The *arr's status: downloading, completed, failed… */
            status: string;
            title: string;
        };
        /** @description Where this principal is in a library entry. */
        EntryProgress: {
            /** Format: int64 */
            duration: number;
            /** Format: int64 */
            library_id: number;
            /** Format: int64 */
            seconds: number;
            /**
             * Format: int64
             * @description When it was saved, Unix seconds.
             */
            updated_at: number;
            watched: boolean;
        };
        /** @description How a series' release names number its episodes, confirmed by a person on an import. */
        EpisodeOffsetOut: {
            /** Format: int64 */
            created_at: number;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            /**
             * Format: int64
             * @description The season the names give; null for absolute numbers.
             */
            name_season?: number | null;
            /**
             * Format: int64
             * @description The *arr's season.
             */
            season: number;
            /** Format: int64 */
            series_arr_id: number;
            /**
             * Format: int64
             * @description The name's episode number minus the *arr's.
             */
            shift: number;
            /** @description The series; null once it left the library. */
            title?: string | null;
        };
        /** @description One block of a chapter. */
        EpubBlock: {
            alt: string;
            /**
             * Format: int32
             * @description How far a list item or quote is nested.
             */
            depth: number;
            /** @description `p`, `h1` to `h6`, `quote`, `li`, `pre`, `hr` or `image`. */
            kind: string;
            /** @description A list item's bullet or number; empty on the follow-up paragraphs of an item. */
            marker: string;
            /** @description An image's place in the book's manifest (`/epub/resources/{n}`). */
            resource?: number | null;
            runs: components["schemas"]["EpubRun"][];
        };
        EpubChapter: {
            blocks: components["schemas"]["EpubBlock"][];
            /** @description The chapter was longer than what is shown. */
            cut: boolean;
            title: string;
        };
        EpubChapterRef: {
            index: number;
            title: string;
        };
        EpubInfo: {
            authors: string[];
            chapters: components["schemas"]["EpubChapterRef"][];
            language: string;
            title: string;
        };
        /** @description A piece of text with one style. */
        EpubRun: {
            bold: boolean;
            code: boolean;
            italic: boolean;
            sub: boolean;
            sup: boolean;
            text: string;
        };
        ErrorBody: {
            error: components["schemas"]["ErrorDetail"];
        };
        ErrorCountOut: {
            /** @description `timeout`, `indexer_unreachable`, `indexer_rate_limited`, `indexer_auth_failed`, ... */
            code: string;
            /** Format: int64 */
            count: number;
        };
        ErrorDetail: {
            code: string;
            message: string;
            request_id: string;
        };
        /** @description Everything known about one candidate's mapping, per source. */
        Evidence: {
            arm?: components["schemas"]["Answer"] | null;
            fribb?: components["schemas"]["Answer"] | null;
            kometa?: components["schemas"]["Answer"] | null;
            manual?: components["schemas"]["Answer"] | null;
            /**
             * @description TMDB movie ids (movies only). For a movie the TVDB answers above only
             *     name its franchise's series.
             */
            movie?: components["schemas"]["MovieEvidence"];
            prequel?: components["schemas"]["PrequelAnswer"] | null;
        };
        /** @description How the filter judges one release, and why (spec §8). */
        Explanation: {
            edition?: string | null;
            file?: components["schemas"]["FileFacts"] | null;
            group?: string | null;
            /** Format: int64 */
            instance_id: number;
            /** @description The library item it was judged against (its title), if any. */
            item?: string | null;
            /** @description The languages the *arr will decide on, `None` when not sure. */
            languages?: string[] | null;
            /** @description Why the languages are unknown, when a format needs them (e.g. `no_item`). */
            languages_unknown?: string | null;
            original_language?: string | null;
            /** Format: int64 */
            profile_id?: number | null;
            profiles: components["schemas"]["ProfileAnswer"][];
            /** @description The parsed quality, `None` when predatarr is not sure of it. */
            quality?: string | null;
            /**
             * @description Why the quality is unknown (the parser's reason, e.g. `no_source_no_resolution`,
             *     `versions_differ`).
             */
            quality_unparsed?: string | null;
            /**
             * @description An RSS release judged by the library item it names, which the instance only records
             *     (`filter_rss_items` is `log`): nothing is removed for it.
             */
            recorded: boolean;
            release_profiles: components["schemas"]["ReleaseProfileAnswer"][];
            /**
             * Format: int64
             * @description Sonarr: 1 single episode, 2 multi-episode, 3 season pack, 0 unknown.
             */
            release_type?: number | null;
            revised: boolean;
            rule?: string | null;
            size_limit?: components["schemas"]["SizeAnswer"] | null;
            /**
             * Format: int64
             * @description The largest release the *arr takes at all, in bytes.
             */
            size_maximum?: number | null;
            /** @description `remove`, `keep` or `keep_unsure`. */
            verdict: string;
            /** Format: int32 */
            year?: number | null;
        };
        /** @description An external subtitle file's language and flags. */
        ExternalSub: {
            forced: boolean;
            lang?: string | null;
            path: string;
            sdh: boolean;
        };
        ExtraFilesFix: {
            /** @description The values the dialog showed as current. */
            expected: components["schemas"]["Fields"];
        };
        ExtraFilesOut: {
            /** @description False for Sonarr, whose subtitles predatarr reads from the folder listing. */
            applies: boolean;
            /**
             * Format: int64
             * @description When predatarr last changed them, while Undo can still put them back.
             */
            changed_at?: number | null;
            current: components["schemas"]["Fields"];
            /** @description Fields Undo left because someone changed them since. */
            left: string[];
            /** @description predatarr sees external subtitles with the current settings. */
            ok: boolean;
            proposed?: components["schemas"]["Fields"] | null;
        };
        FacetCount: {
            /** Format: int64 */
            count: number;
            value: string;
        };
        /** @description One choice of a facet and how many releases have it. */
        FacetValue: {
            count: number;
            /** @description What to show. */
            label: string;
            /** @description What to send back as the filter (an indexer id, `1080`, `bluray`, …). */
            value: string;
        };
        Facets: {
            /** Format: int64 */
            blocked: number;
            /** @description Blocked items per reason (ignoring the `blocked` and `blocked_reason` filters). */
            blocked_reasons: {
                [key: string]: number;
            };
            /** @description Counts per instance id (ignoring the `instance` filter). */
            instance: {
                [key: string]: number;
            };
            /** @description Actionable items per violation kind (ignoring the `kind` filter). */
            kind: {
                [key: string]: number;
            };
            /** @description Counts per status (ignoring the `status` filter). */
            status: {
                [key: string]: number;
            };
            /**
             * Format: int64
             * @description Items that pass every filter and whose status unclear subtitle data alone decides.
             */
            subs_unclear: number;
            /** Format: int64 */
            total: number;
        };
        /** @description What the fetcher did since the connections were last set up. */
        FetchStatus: {
            cache_bytes: number;
            cache_capacity_bytes: number;
            /** Format: int64 */
            cache_hits: number;
            /** Format: int64 */
            fetched: number;
            /** @description Articles being fetched right now. */
            in_flight: number;
            /** Format: int64 */
            missing: number;
            /** Format: int64 */
            retries: number;
            /** Format: int64 */
            unavailable: number;
            /**
             * Format: int64
             * @description Times a read waited for a paused provider instead of failing.
             */
            waits: number;
        };
        /** @description The two fields as they are, or as the fix leaves them. */
        Fields: {
            extra_file_extensions: string;
            import_extra_files: boolean;
        };
        /** @description A movie file or episode file as the detail page shows it. */
        FileDetail: {
            /** Format: double */
            audio_channels?: number | null;
            audio_codec?: string | null;
            /** @description As the *arr's media info lists them, e.g. `eng/ger`. */
            audio_languages?: string | null;
            /** Format: int64 */
            custom_format_score?: number | null;
            cutoff_not_met?: boolean | null;
            /** Format: int64 */
            date_added?: number | null;
            edition?: string | null;
            /**
             * Format: int64
             * @description The *arr's file id.
             */
            id: number;
            languages: string[];
            /** @description `1920x1080`. */
            media_resolution?: string | null;
            quality: string;
            relative_path: string;
            release_group?: string | null;
            /** Format: int64 */
            resolution?: number | null;
            /** @description `1:58:22`. */
            run_time?: string | null;
            scene_name?: string | null;
            /** Format: int64 */
            season?: number | null;
            /** Format: int64 */
            size: number;
            subtitles?: string | null;
            /** Format: int64 */
            video_bit_depth?: number | null;
            video_codec?: string | null;
            video_dynamic_range?: string | null;
        };
        FileEvidence: {
            /** @description `None`: the *arr has no mediaInfo for the file. */
            audio?: components["schemas"]["Track"][] | null;
            /** Format: int64 */
            cf_score: number;
            cutoff_not_met: boolean;
            embedded_subs?: components["schemas"]["Track"][] | null;
            /**
             * Format: int64
             * @description When a movie's `external_subs` were fetched (Unix seconds); reused for 24 h. An episode's are
             *     read with every sync of its series and have no date.
             */
            external_fetched_at?: number | null;
            /** @description `None`: not fetched (or the fetch failed). */
            external_subs?: components["schemas"]["ExternalSub"][] | null;
            /** Format: int64 */
            file_id: number;
            quality: components["schemas"]["QualityInfo"];
            relative_path: string;
            /** @description Languages the *arr parsed from the release name. */
            release_langs: components["schemas"]["Track"][];
            release_name?: string | null;
            /**
             * @description The *arr holds the file to be a revision of its quality: a PROPER, REPACK, v2 or REAL. While
             *     its "Propers and Repacks" is not "Do not Prefer", only a release marked at least as high,
             *     or one of a better quality, replaces such a file.
             */
            revised?: boolean;
            /** @description The *arr reported both `cf_score` and `cutoff_not_met` (they are 0 and false otherwise). */
            scored?: boolean;
            /** Format: int64 */
            size: number;
        };
        /**
         * @description What the upgrade rule needs of an item's file. Only made when the *arr reported its score and
         *     cutoff state, so a missing value never reads as "cutoff met".
         */
        FileFacts: {
            /** Format: int64 */
            cf_score: number;
            cutoff_not_met: boolean;
            quality: string;
            revision: components["schemas"]["FileRevision"];
        };
        /**
         * @description Where an item's file stands against a first release of its own quality, as the *arr's upgrade
         *     rules see it (spec §4.3).
         * @enum {string}
         */
        FileRevision: "first" | "held" | "unknown";
        FilmCollection: {
            missing: number;
            owned: number;
            /**
             * @description Every part, oldest first. Those a Radarr excludes are left out, and unless `upcoming` those not
             *     out yet.
             */
            parts: components["schemas"]["CollectionPart"][];
            presets: components["schemas"]["CollectionPreset"][];
            title: string;
            /** Format: int64 */
            tmdb_id: number;
        };
        FilterDay: {
            /** Format: int64 */
            below_min_format_score: number;
            /**
             * Format: int64
             * @description UTC day number (Unix seconds / 86 400).
             */
            day: number;
            /** Format: int64 */
            judged: number;
            /**
             * Format: int64
             * @description Kept by the RSS guards (never empty, oldest release stays).
             */
            kept_guard: number;
            /**
             * Format: int64
             * @description Kept because something could not be judged for sure.
             */
            kept_unknown: number;
            /** Format: int64 */
            not_an_upgrade: number;
            /** Format: int64 */
            quality_not_allowed: number;
            /** Format: int64 */
            release_profile: number;
            /**
             * Format: int64
             * @description Removed, or in `log` mode would have been.
             */
            removed: number;
            /** Format: int64 */
            size_limit: number;
        };
        FilterDiagCount: {
            /** Format: int64 */
            count: number;
            key: string;
        };
        FilterDiagFormatReport: {
            conditions: components["schemas"]["FilterDiagCount"][];
            /** Format: int64 */
            id: number;
            name: string;
            /** Format: int64 */
            only: number;
            /** Format: int64 */
            unknown: number;
        };
        FilterDiagProfileReport: {
            /** Format: int64 */
            id: number;
            name?: string | null;
            /** Format: int64 */
            unsure: number;
        };
        /**
         * @description What `GET /api/v1/instances/{id}/release-filter/diagnostics` answers, and the AI API's copy
         *     of it (spec §7.1).
         */
        FilterDiagReport: {
            /** @description Scored formats left unknown in a straddling score, most often first. */
            formats: components["schemas"]["FilterDiagFormatReport"][];
            /** @description Unsure releases whose unknown languages left a scored language format unknown, per why. */
            languages_unknown: components["schemas"]["FilterDiagCount"][];
            /** @description Unsure releases with only one such rule. */
            only: components["schemas"]["FilterDiagCount"][];
            /** @description Unsure releases per profile that could not decide. */
            profiles: components["schemas"]["FilterDiagProfileReport"][];
            /** @description Unsure releases per parsed quality a judging profile does not list. */
            quality_not_listed: components["schemas"]["FilterDiagCount"][];
            /** @description Unsure releases per reason the quality parser gave up. */
            quality_unparsed: components["schemas"]["FilterDiagCount"][];
            /** @description The last unsure releases, newest first. */
            recent: components["schemas"]["FilterDiagSample"][];
            /** @description Unsure releases per rule that could not decide (one release can count under several). */
            routes: components["schemas"]["FilterDiagCount"][];
            /** @description The example keys and how many examples each holds. */
            sample_keys: components["schemas"]["FilterDiagCount"][];
            /** @description The examples of the keys asked for, newest first. */
            samples: {
                [key: string]: components["schemas"]["FilterDiagSample"][];
            };
            /** @description Every judgement, by scope. */
            scopes: {
                [key: string]: components["schemas"]["FilterDiagTally"];
            };
            /**
             * Format: int64
             * @description Unix seconds the counting started (the first judged page since the server started).
             */
            since: number;
            /**
             * Format: int64
             * @description Releases kept unsure.
             */
            unsure: number;
            /** @description Unsure releases per reason the upgrade rule could not decide. */
            upgrade: components["schemas"]["FilterDiagCount"][];
        };
        /** @description An unsure release, as the filter saw it. */
        FilterDiagSample: {
            /** Format: int64 */
            at: number;
            file?: components["schemas"]["FileFacts"] | null;
            group?: string | null;
            /** Format: int64 */
            indexer_id: number;
            /** @description The library item it was judged against, if any. */
            item?: string | null;
            languages?: string[] | null;
            /** @description Why the languages are unknown (when a format needs them). */
            languages_unknown?: string | null;
            profiles: components["schemas"]["FilterDiagSampleProfile"][];
            quality?: string | null;
            /** @description Why the quality is unknown. */
            quality_unparsed?: string | null;
            /** @description Every rule that could not decide for some profile. */
            routes: string[];
            scope: components["schemas"]["FilterDiagScope"];
            /** Format: int64 */
            size: number;
            title: string;
        };
        /** @description A custom format of one profile that was unknown for an example release. */
        FilterDiagSampleFormat: {
            /** Format: int64 */
            id: number;
            name: string;
            /** Format: int64 */
            score: number;
            /** @description `Implementation 'name': why` of each condition that answered unknown. */
            unknown: string[];
        };
        /** @description One judging profile's answer for an example release. */
        FilterDiagSampleProfile: {
            /** @description What this profile could not decide ([`routes`]). */
            doubts: string[];
            /** @description With a score doubt: the formats it scores that were unknown. */
            formats: components["schemas"]["FilterDiagSampleFormat"][];
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            min_format_score: number;
            name: string;
            /** @description The rule that rejects the release for sure, if one does. */
            rule?: string | null;
            /** Format: int64 */
            score_high: number;
            /** Format: int64 */
            score_low: number;
        };
        /**
         * @description Which releases a page is judged for (spec §3.1).
         * @enum {string}
         */
        FilterDiagScope: "rss" | "rss_item" | "text_search" | "id_not_in_library" | "item_without_profile" | "season_search" | "item_without_file" | "item_with_file";
        /** @description The counters of one scope. */
        FilterDiagTally: {
            /** Format: int64 */
            below_min_format_score: number;
            /** Format: int64 */
            judged: number;
            /** Format: int64 */
            kept_guard: number;
            /** Format: int64 */
            kept_sure: number;
            /** Format: int64 */
            kept_unsure: number;
            /** Format: int64 */
            not_an_upgrade: number;
            /** Format: int64 */
            quality_not_allowed: number;
            /** Format: int64 */
            release_profile: number;
            /** Format: int64 */
            removed: number;
            /** Format: int64 */
            size_limit: number;
        };
        /** @description What the filter works with for this instance. */
        FilterEngine: {
            /** @description Formats with a pattern that did not compile. */
            broken: string[];
            formats: number;
            profiles: number;
            /** @description Profiles used by an item: they judge RSS and searches for unknown items. */
            profiles_in_use: number;
            /**
             * Format: int64
             * @description Patterns switched off after running into the backtracking limit.
             */
            runaway_patterns: number;
            /** @description Specifications always judged "unknown", by implementation. */
            unsupported: components["schemas"]["Unsupported"][];
        };
        /**
         * @description What the proxy does with releases an instance would reject anyway
         *     (docs/specs/release-filter.md §7).
         * @enum {string}
         */
        FilterMode: "off" | "log" | "on";
        FilterReport: {
            /** @description Oldest first. */
            days: components["schemas"]["FilterDay"][];
            engine?: components["schemas"]["FilterEngine"] | null;
            /** Format: int64 */
            instance_id: number;
            mode: components["schemas"]["FilterMode"];
            /** @description The last removals (at most 200), newest first; kept in memory only. */
            recent: components["schemas"]["Removal"][];
            /**
             * Format: int64
             * @description The server's current UTC day number; `days` covers the days up to it.
             */
            today: number;
            upgrades: boolean;
        };
        /**
         * @description What the filter judges with (the *arr's profiles and custom formats as predatarr read them at
         *     the last sync), so a judgement can be checked by hand.
         */
        FilterRules: {
            /** @description The *arr's custom formats with their specifications. */
            formats: Record<string, never>[];
            /** @description Profiles used by an item: they judge RSS and searches for unknown items. */
            in_use: number[];
            /** Format: int64 */
            instance_id: number;
            /**
             * @description Its sizes per quality in MB per minute, its largest size in MB (0: any) and its enabled release
             *     profiles; `null` for what could not be read.
             */
            limits: Record<string, never>;
            /** @description The *arr's quality profiles. */
            profiles: Record<string, never>[];
        };
        /** @description Item counts at the end of a day, as on the dashboard. */
        FindingCounts: {
            /**
             * Format: int64
             * @description Actionable (violation or missing) items per kind; an item can count in several.
             */
            audio: number;
            /** Format: int64 */
            blocked: number;
            /** Format: int64 */
            excluded: number;
            /** Format: int64 */
            ignored: number;
            /** Format: int64 */
            missing: number;
            /** Format: int64 */
            ok: number;
            /** Format: int64 */
            quality: number;
            /** Format: int64 */
            subtitle: number;
            /** Format: int64 */
            total: number;
            /** Format: int64 */
            unknown: number;
            /** Format: int64 */
            violation: number;
        };
        /** @enum {string} */
        Forced: "exclude" | "include" | "only";
        /** @description The estimate held against what the daily counts measured over the same window. */
        ForecastCheck: {
            /**
             * Format: int64
             * @description Day-to-day steps the measured change covers (jumps left out).
             */
            days: number;
            /**
             * Format: int64
             * @description Open findings (below target or without a file) at the window's first snapshot and now.
             */
            from_open: number;
            /**
             * Format: int64
             * @description Days left out because the count jumped by more than 5 % at once (a target edit, a first
             *     sync): not something hunting did.
             */
            jumps: number;
            /**
             * Format: double
             * @description The measured change per day; positive grows.
             */
            measured_per_day: number;
            /**
             * Format: double
             * @description What the estimate expects per day: new findings minus fixes; `null` without an estimate.
             */
            predicted_per_day?: number | null;
            /** Format: int64 */
            to_open: number;
            /**
             * @description `agrees`; `disagrees` (one says shrinking, the other growing); `slower` (both shrink, but
             *     the counts at under a quarter of the pace expected); `unknown` (under a week of counts, or no
             *     estimate).
             */
            verdict: string;
        };
        /** @description One forecast's figures. */
        ForecastEstimate: {
            /**
             * Format: double
             * @description Days until nothing waits, at the fixes seen so far. `null` when that cannot be told.
             */
            clear_days?: number | null;
            /**
             * Format: double
             * @description Findings fixed per day. `null` on too few fixes to tell.
             */
            fixes_per_day?: number | null;
            /**
             * Format: double
             * @description Items those searches cover per day.
             */
            items_per_day: number;
            /**
             * @description What holds the round: `daily_search_cap`, `hourly_search_cap`, `batch`, `daily_upgrade_cap`,
             *     `indexers`, `pace`, `cooldown` or `none`.
             */
            limited_by: string;
            /**
             * Format: double
             * @description Days to search everything that waits once. `null` when nothing can be searched.
             */
            round_days?: number | null;
            /**
             * Format: double
             * @description Searches per day while the round lasts.
             */
            searches_per_day: number;
            /** @description `clear`, `shrinking`, `growing`, `unknown` or `off`. */
            trend: string;
        };
        /** @description Open findings the hunt would not search, per reason. Nothing here enters the estimate. */
        ForecastHeld: {
            /**
             * Format: int64
             * @description In a lane whose batch size is 0.
             */
            batch_off: number;
            /**
             * Format: int64
             * @description The *arr's profile cannot reach the target, or no release in the language exists.
             */
            blocked: number;
            /**
             * Format: int64
             * @description Attempts used up.
             */
            given_up: number;
            /**
             * Format: int64
             * @description Ignored by a person.
             */
            ignored: number;
            /**
             * Format: int64
             * @description Being searched or downloaded now; it waits again if that does not fix it.
             */
            in_progress: number;
            /**
             * Format: int64
             * @description Imported again and again without a fix.
             */
            looping: number;
            /**
             * Format: int64
             * @description A fresh release check found nothing a search could use.
             */
            no_release: number;
            /**
             * Format: int64
             * @description Of a kind this instance does not hunt, such as subtitles left to Bazarr or only reported.
             */
            not_hunted: number;
        };
        ForecastOut: {
            instances: components["schemas"]["InstanceForecast"][];
            targets: components["schemas"]["TargetBudget"][];
            /**
             * Format: int64
             * @description Days the figures are measured over.
             */
            window_days: number;
        };
        /** @description The estimate with one setting changed. */
        ForecastScenario: {
            estimate: components["schemas"]["ForecastEstimate"];
            /** Format: int32 */
            from: number;
            /**
             * @description `daily_search_cap`, `hourly_search_cap`, `batch` (both batch sizes together),
             *     `daily_upgrade_cap`, `cycle_interval` or `item_cooldown`.
             */
            setting: string;
            /** Format: int32 */
            to: number;
        };
        /**
         * @description AniList `MediaFormat`.
         * @enum {string}
         */
        Format: "TV" | "TV_SHORT" | "ONA" | "OVA" | "SPECIAL" | "MOVIE" | "MUSIC" | "OTHER";
        /** @description A custom format's answer for the release, with its score in one profile. */
        FormatAnswer: {
            /** Format: int64 */
            id: number;
            matched: components["schemas"]["Tri"];
            name: string;
            /** Format: int64 */
            score: number;
            /** @description When unknown: each condition that answered unknown, `Implementation 'name': why`. */
            unknown: string[];
        };
        FormatChange: {
            /** @description `create` or `delete`. */
            action: string;
            name: string;
        };
        /**
         * @description Files per format: how many of an instance's files use each video codec, HDR type, resolution,
         *     audio codec and container (docs/specs/library-browser.md §7).
         */
        FormatCounts: {
            audio_codec: components["schemas"]["FacetCount"][];
            container: components["schemas"]["FacetCount"][];
            /**
             * Format: int64
             * @description Files counted.
             */
            files: number;
            hdr: components["schemas"]["FacetCount"][];
            /**
             * Format: int64
             * @description `null` for the total over the instances.
             */
            instance_id?: number | null;
            instance_name?: string | null;
            /** @description Highest first. */
            resolution: components["schemas"]["FacetCount"][];
            /** @description Most files first; `Unknown` where the *arr gave no value. */
            video_codec: components["schemas"]["FacetCount"][];
        };
        FormatRow: {
            /** Format: int64 */
            cutoff_after: number;
            /** Format: int64 */
            cutoff_before: number;
            fixable_after: boolean;
            /**
             * Format: int64
             * @description Items on the profile whose target wants the language.
             */
            items: number;
            language: string;
            language_after?: string | null;
            /** @description Radarr's profile language, before and after. */
            language_before?: string | null;
            language_name: string;
            /** Format: int64 */
            profile_id: number;
            profile_name: string;
            /** Format: int64 */
            score_after: number;
            /** Format: int64 */
            score_before: number;
            /** @description A format of the user's that already scores the language in this profile. */
            scored_by?: string | null;
            upgrade_allowed_after: boolean;
            upgrade_allowed_before: boolean;
        };
        FormatsApply: {
            /** @description The `plan_hash` of the plan that was shown. */
            plan_hash: string;
        };
        FormatsOut: {
            formats: components["schemas"]["FormatChange"][];
            /** @description Nothing to write. */
            in_sync: boolean;
            /** Format: int64 */
            last_applied_at?: number | null;
            last_error?: string | null;
            /** @description Changes predatarr made that someone changed since; they stay as they are. */
            left: string[];
            /** @description predatarr's formats or profile edits are in the *arr, whatever the mode. */
            managed: boolean;
            mode: components["schemas"]["ArrWriteMode"];
            /** @description Send it back with Apply. */
            plan_hash: string;
            profiles: components["schemas"]["ProfileChange"][];
            rows: components["schemas"]["FormatRow"][];
            /** Format: int32 */
            score: number;
            /** @description Wanted languages without a format, and why. */
            skipped: string[];
            /** @description Formats named like predatarr's that it did not make. */
            unmanaged: string[];
        };
        /** @description Usenet releases checked before the *arr got them (spec §5.8). */
        GrabCheckOut: {
            /**
             * Format: int64
             * @description Releases whose articles were asked about and decided.
             */
            checked: number;
            /**
             * Format: int64
             * @description Releases refused as incomplete (a repeat inside the remembered time counts again).
             */
            incomplete: number;
            /**
             * Format: int64
             * @description Releases that went through unchecked: the providers did not answer in time or could not be used.
             */
            unchecked: number;
        };
        /** @description One page of the groups left out, and how many there are in all. */
        GroupBlockList: {
            items: components["schemas"]["GroupBlockOut"][];
            /** Format: int64 */
            total: number;
        };
        /** @description A group left out for one movie or series. */
        GroupBlockOut: {
            /**
             * Format: int64
             * @description The *arr's id of the movie or series.
             */
            arr_id: number;
            /** Format: int64 */
            created_at: number;
            /**
             * Format: int64
             * @description Unix seconds: when the group is let through again.
             */
            expires_at: number;
            /** Format: int64 */
            id: number;
            /**
             * Format: int64
             * @description Imports of the looping item that brought the block.
             */
            imports: number;
            /** @description `movie` or `series`. */
            kind: string;
            release_group: string;
            /** @description Its title, when the library has it. */
            title?: string | null;
        };
        GroupHunt: {
            /** @description Count only, queue nothing. */
            dry_run?: boolean;
            /** Format: int64 */
            instance_id: number;
            /**
             * Format: int64
             * @description One season (0 is the specials); omit for every season of the series.
             */
            season?: number | null;
            /**
             * Format: int64
             * @description The series' id in the *arr.
             */
            series_arr_id: number;
        };
        GroupHuntResult: {
            /**
             * Format: int64
             * @description Episodes that need a fix and are not ignored or being searched: the ones the hunt covers.
             */
            items: number;
            /**
             * Format: int64
             * @description Episodes queued (0 for a dry run).
             */
            queued: number;
            /**
             * Format: int64
             * @description Season searches the hunt sends, which is also the search units it costs.
             */
            searches: number;
        };
        Guide: {
            /**
             * Format: int64
             * @description Connections of enabled backup providers, used only when a primary lacks an article.
             */
            backup_connections: number;
            /** Format: double */
            mbps_per_connection: number;
            /** @description Enabled providers. */
            providers: components["schemas"]["GuideProvider"][];
            tiers: components["schemas"]["GuideTier"][];
            /**
             * Format: int64
             * @description Connections of the enabled primary providers: what streams run on.
             */
            total_connections: number;
            /** @description Shown next to the connection counts. */
            warning: string;
        };
        GuideProvider: {
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            max_connections: number;
            name: string;
            /** Format: int64 */
            priority: number;
        };
        GuideTier: {
            /** Format: int32 */
            connections_max: number;
            /**
             * Format: int32
             * @description Connections one stream of this tier needs, at the lowest and the highest bit rate.
             */
            connections_min: number;
            /** Format: int32 */
            mbit_max: number;
            /** Format: int32 */
            mbit_min: number;
            name: string;
            /**
             * Format: int32
             * @description Streams of this tier the configured primary connections carry at once (at the highest rate).
             */
            streams: number;
        };
        Health: {
            status: string;
        };
        HealthCheck: {
            /** @description What it breaks for predatarr: `search`, `download`, `import` or `other`. */
            affects: string;
            message: string;
            source: string;
            /** @description `notice`, `warning` or `error`. */
            type: string;
            wiki_url?: string | null;
        };
        HealthOut: {
            /** Format: int64 */
            fetched_at?: number | null;
            /**
             * @description Automatic searches are held back while `IndexerSearchCheck` is listed, or while no download
             *     client works (and the gates are on).
             */
            gate: boolean;
            /** @description Why: `indexers` or `download_client`. */
            gate_reason?: string | null;
            items: components["schemas"]["HealthCheck"][];
            last_error?: string | null;
        };
        HealthSummary: {
            errors: number;
            /** @description The first error or warning about searching, downloading or importing. */
            first?: string | null;
            /**
             * @description Automatic searches are held back: the *arr says it cannot search or has no working
             *     download client.
             */
            gate: boolean;
            /** @description Why: `indexers` or `download_client`. */
            gate_reason?: string | null;
            warnings: number;
        };
        /** @description A library answer held back by the shrink guard. */
        HeldLibrary: {
            /**
             * @description Items that had a file and came back without one, when that is what held the answer
             *     (0: it was held for having far fewer items).
             */
            lost_files?: number;
            /** @description Items the *arr returned. */
            returned: number;
            /** @description Items stored before. */
            stored: number;
        };
        /** @description One UTC day, or one UTC hour when asked for hours. */
        HistoryDay: {
            /**
             * Format: int64
             * @description Items covered by hunts that finished.
             */
            checked: number;
            /** @description `YYYY-MM-DD`, UTC; `YYYY-MM-DDTHH` for an hour. */
            date: string;
            /**
             * Format: int64
             * @description Hunts that failed or were aborted.
             */
            failed_hunts: number;
            findings?: components["schemas"]["FindingCounts"] | null;
            /**
             * Format: int64
             * @description Of those, no longer violating when the hunt finished.
             */
            fixed: number;
            /**
             * Format: int64
             * @description Hunts that started in this period.
             */
            hunts: number;
            /**
             * Format: int64
             * @description Queue imports completed this day.
             */
            imports: number;
            /**
             * Format: int64
             * @description Queue removals completed this day.
             */
            removals: number;
            /**
             * Format: int64
             * @description Search units those hunts used (rescans use none).
             */
            searches: number;
            /**
             * Format: int64
             * @description Items the cycle picked as upgrades.
             */
            upgrades: number;
        };
        HistoryOut: {
            /** @description Oldest first, one entry per day (or hour) in the range, the current one last. */
            days: components["schemas"]["HistoryDay"][];
            /** @description `day` or `hour`: the span of each entry. */
            granularity: string;
        };
        HuntInfo: {
            /** Format: int64 */
            attempts: number;
            chance?: components["schemas"]["ChanceOut"] | null;
            /** Format: int64 */
            cooldown_until?: number | null;
            /**
             * Format: int64
             * @description Searches in a row that brought nothing (no grab). Each makes the wait after the next one
             *     longer (SPEC §5.4); a grab, an import, a file or target change, a person's hunt or a new
             *     release of the title sets it back to 0.
             */
            empty_searches: number;
            ignore_reason?: string | null;
            /** Format: int64 */
            ignored_until?: number | null;
            /** Format: int64 */
            last_searched_at?: number | null;
            /**
             * Format: int64
             * @description Seconds the item will wait after its next search if that brings nothing too.
             */
            next_wait_secs: number;
            /** @description Why the last attempt ended without a fix, as a code (e.g. `bazarr_no_subtitle`). */
            note?: string | null;
            state: string;
        };
        HuntItem: {
            /** Format: int64 */
            episode?: number | null;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            season?: number | null;
            title: string;
        };
        HuntOut: {
            /** @description MoviesSearch, EpisodeSearch, SeasonSearch, RescanMovie or RescanSeries. */
            command: string;
            /** Format: int64 */
            created_at: number;
            /** Format: int64 */
            dispatched_at?: number | null;
            /** Format: int64 */
            finished_at?: number | null;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            item_count: number;
            /** @description The first 25 items. */
            items: components["schemas"]["HuntItem"][];
            outcome: components["schemas"]["HuntOutcome"];
            /** @description Of those first items, how many were deleted since and are left out of `items`. */
            removed: number;
            /** Format: int64 */
            search_units: number;
            /** Format: int64 */
            season?: number | null;
            state: string;
            /** @description `auto` or `manual`. */
            trigger: string;
        };
        /** @description What a hunt achieved, filled in when it finishes. */
        HuntOutcome: {
            /** @description Error code when the *arr refused the command. */
            error?: string | null;
            /** @description Releases it grabbed. Absent on hunts from before this was recorded. */
            grabbed?: number | null;
            /** @description Of those, how many were imported. */
            imported?: number | null;
            /** @description Items the command covered. */
            items?: number | null;
            /** @description Of those, still in violation or missing when it finished. */
            still_violating?: number | null;
        };
        /**
         * @description Hunt policy a target sets for its own items, over the instance's settings (SPEC §5.7). An unset
         *     field uses the instance's value.
         */
        HuntOverrides: {
            hunt_audio?: boolean | null;
            hunt_missing?: boolean | null;
            hunt_quality?: boolean | null;
            subtitle_fix?: components["schemas"]["SubtitleFix"] | null;
        };
        HuntStatus: {
            /** Format: int64 */
            consecutive_failures: number;
            /** Format: int32 */
            daily_cap: number;
            /** Format: int32 */
            daily_upgrade_cap: number;
            /** Format: int32 */
            hourly_cap: number;
            /** Format: int64 */
            last_cycle_at?: number | null;
            /** @description Error code of the last cycle, if it failed (e.g. `instance_auth_failed`). */
            last_cycle_error?: string | null;
            outstanding?: components["schemas"]["HuntOut"] | null;
            /**
             * Format: int64
             * @description Bytes still to download in the *arr queue when last checked (downloads a person left
             *     alone are included here; the hunt's byte gate leaves them out).
             */
            queue_bytes?: number | null;
            /** Format: int64 */
            queue_checked_at?: number | null;
            /**
             * Format: int64
             * @description The *arr download queue size when last checked.
             */
            queue_total?: number | null;
            /**
             * Format: int64
             * @description When `schedule_open` next flips (Unix seconds); `null` without a window.
             */
            schedule_changes_at?: number | null;
            /** @description False while the schedule window keeps the cycle from sending commands. */
            schedule_open: boolean;
            /** Format: int64 */
            units_last_day: number;
            /**
             * Format: int64
             * @description Search units spent in the last hour / 24 hours (sliding windows).
             */
            units_last_hour: number;
            /**
             * Format: int64
             * @description Of those, the ones still downloading.
             */
            upgrades_downloading: number;
            /**
             * Format: int64
             * @description Real upgrades in the last 24 hours, vs. daily_upgrade_cap: releases the
             *     cycle's searches grabbed for items with a file, imported or still downloading.
             */
            upgrades_last_day: number;
        };
        IdName: {
            /** Format: int64 */
            id: number;
            name: string;
        };
        /** @description One release to load the pictures of: what `/search` gave for it. */
        ImageRelease: {
            /** Format: int64 */
            indexer: number;
            /** @description The release's token (the last part of its `download` path). */
            token: string;
        };
        ImageStateIn: {
            /** @description 1 to 200 keys from `ReleaseImages::key`. */
            keys: string[];
        };
        ImagesOut: {
            /** @description In the order asked for. */
            releases: components["schemas"]["ReleaseImages"][];
        };
        ImportOut: {
            /** @description Whether the targets were created. All or none: one invalid entry refuses the file. */
            imported: boolean;
            targets: components["schemas"]["ImportedTarget"][];
        };
        ImportedTarget: {
            /** @description Why the entry is not valid; safe to show. */
            error?: string | null;
            /**
             * Format: int64
             * @description The target created, or `None` when the file was refused.
             */
            id?: number | null;
            /** @description The name in the file. */
            name: string;
            /** @description The name it was saved under when the file's was taken (`"name (2)"`). */
            saved_as?: string | null;
        };
        IncExc: {
            /** @default [] */
            exclude_any: string[];
            /** @default [] */
            include_any: string[];
        };
        IndexerBulk: {
            action: components["schemas"]["BulkAction"];
            edit?: components["schemas"]["BulkEdit"] | null;
            /** @description 1–200 indexer ids; every one must exist. */
            ids: number[];
        };
        IndexerBulkResult: {
            /** @description The indexers the action reached. */
            changed: number[];
            /**
             * Format: int64
             * @description Links made by `link_all`.
             */
            links_added: number;
        };
        IndexerIn: {
            /**
             * @description The last day the paid account works, `YYYY-MM-DD` (2000–2199): predatarr reminds 14 and 3 days
             *     before it and when it has passed. Omit to keep the stored date; `null` removes it.
             */
            account_ends_on?: string | null;
            allow_http?: boolean;
            /** @description Write-only. Required for a new indexer, whenever the URL, API path or protocol changes, and for a new saved proxy under `allow_http`. A proxy over https or going direct needs none. */
            api_key?: string | null;
            api_path?: string;
            base_url: string;
            /**
             * Format: int64
             * @description Serve a cached search or RSS answer only while it is younger than this many minutes (1–43200);
             *     an older one is replaced by asking the indexer. Omit or `null` for the usual freshness.
             */
            cache_max_age_minutes?: number | null;
            enabled?: boolean;
            /**
             * Format: int64
             * @description Release files per UTC day (1–1000000); omit for no limit.
             */
            grabs_per_day?: number | null;
            grabs_unit?: string | null;
            /**
             * @description Name predatarr Sonarr to this indexer (its `User-Agent` and `Accept`), for an indexer that
             *     answers only the programs on its list. Omit to keep the stored choice (default off).
             */
            identify_as_sonarr?: boolean | null;
            /**
             * @description The indexer ignores the ids it announces (its id searches bring other titles): leave the ids
             *     out and search it by the library item's title instead. Default `false`.
             */
            ignores_ids?: boolean;
            /** @description On create only: link the new indexer to every instance at once, with the default link settings. */
            link_all?: boolean;
            /**
             * Format: int64
             * @description Most upstream calls at once (1–10).
             */
            max_concurrent?: number;
            /**
             * Format: int64
             * @description Least milliseconds between two upstream calls (0–60000).
             */
            min_interval_ms?: number;
            /**
             * @description What MULTi in a release name means on this indexer: up to 8 language codes, `$original` for the
             *     title's own and at least one other. Sonarr and Radarr are told so for each such release. Omit to
             *     keep the stored list; empty says nothing.
             */
            multi_languages?: string[] | null;
            name: string;
            /**
             * Format: int64
             * @description 1–50, lower is preferred (the *arr's indexer priority).
             */
            priority?: number;
            protocol: components["schemas"]["Protocol"];
            /**
             * Format: int64
             * @description The saved proxy to reach the indexer through. Omit to keep the stored one; `null` goes direct.
             */
            proxy_id?: number | null;
            /**
             * Format: int64
             * @description Upstream queries per UTC day (1–1000000); omit for no limit. Usenet indexers cap API hits.
             */
            queries_per_day?: number | null;
            /**
             * @description What the two limits count over: `day` (default: the UTC calendar day), `rolling` (the last 24
             *     hours) or `hour` (the current UTC hour). Omit to keep the stored choice.
             */
            queries_unit?: string | null;
            /**
             * Format: int64
             * @description Fetch the RSS feeds the *arr poll every this many minutes (5–120), so their polls are
             *     answered from the cache; omit or `null` for off.
             */
            rss_prefetch_minutes?: number | null;
            /**
             * Format: int64
             * @description Seconds to wait for the indexer, 5–25.
             */
            timeout_s?: number;
            /**
             * @description Let the limits the indexer reports itself (caps `apimax`/`grabmax`, rate-limit headers) apply
             *     when stricter. Omit to keep the stored choice (default off).
             */
            use_reported_limits?: boolean | null;
        };
        /** @description One 24-hour limit, estimated from the times the indexer said it was reached (spec §8.3). */
        IndexerLimitOut: {
            /**
             * Format: int64
             * @description predatarr's own daily cap for these calls, if one is set.
             */
            configured?: number | null;
            /**
             * Format: int64
             * @description Calls predatarr made in the 24 hours up to a hit: the median, the fewest and the most.
             *     `null` without a hit whose 24 hours lie in the data.
             */
            estimate?: number | null;
            /** Format: int64 */
            high?: number | null;
            /**
             * Format: int64
             * @description Times the indexer said the limit was reached; consecutive limited hours count once.
             */
            hits: number;
            /**
             * Format: int64
             * @description Unix time of the start of the hour of the latest hit.
             */
            last_hit_at?: number | null;
            /** Format: int64 */
            low?: number | null;
            /**
             * Format: int64
             * @description The most calls in any 24 hours: never limited, the limit is at least this.
             */
            peak_24h: number;
        };
        IndexerLimitsOut: {
            /** @description Release file downloads. */
            downloads: components["schemas"]["IndexerLimitOut"];
            /** @description API calls: caps, RSS and searches. */
            searches: components["schemas"]["IndexerLimitOut"];
        };
        IndexerOut: {
            /** @description The last day the paid account works (`YYYY-MM-DD`), as typed; `null` = not stated. */
            account_ends_on?: string | null;
            allow_http: boolean;
            /** @description The API key itself is never returned. */
            api_key_set: boolean;
            api_path: string;
            /** Format: int64 */
            backoff_until?: number | null;
            base_url: string;
            /**
             * Format: int64
             * @description A cached search or RSS answer older than this many minutes is not served: the indexer is asked
             *     again; `null` = the usual freshness of each kind.
             */
            cache_max_age_minutes?: number | null;
            caps?: components["schemas"]["CapsOut"] | null;
            /** Format: int64 */
            caps_fetched_at?: number | null;
            /** Format: int64 */
            created_at: number;
            enabled: boolean;
            /** Format: int64 */
            failures: number;
            /**
             * Format: int64
             * @description Release files (grabs) allowed per UTC day; `null` = unlimited.
             */
            grabs_per_day?: number | null;
            /** Format: int64 */
            grabs_today: number;
            grabs_unit: string;
            /** Format: int64 */
            grabs_used: number;
            /** Format: int64 */
            id: number;
            /**
             * @description Name predatarr Sonarr to this indexer (its `User-Agent` and `Accept`), for an indexer that
             *     answers only the programs on its list.
             */
            identify_as_sonarr: boolean;
            /**
             * @description The indexer announces id search (tvdbid, imdbid, …) but ignores the ids: predatarr leaves
             *     them out and searches it by the library item's title.
             */
            ignores_ids: boolean;
            last_error?: string | null;
            /** Format: int64 */
            last_ok_at?: number | null;
            /** Format: int64 */
            learned_at?: number | null;
            /**
             * Format: int64
             * @description The daily query limit learned from the indexer's own rate limiting (spec §8.2); `null` when
             *     none. It applies beside a per-day unit, when lower than `queries_per_day`.
             */
            learned_queries_per_day?: number | null;
            /**
             * @description Why it answers nothing new now although `state` may be `ok`: `limit_reached` (the day's
             *     queries are spent), `learned_limit_reached` (the learned limit is), `window_limit_reached`
             *     (a rolling or hourly limit is), `rate_limited` (the indexer said so and predatarr waits);
             *     `null` otherwise.
             */
            limited?: string | null;
            links: components["schemas"]["LinkOut"][];
            /**
             * Format: int64
             * @description Most upstream calls at once.
             */
            max_concurrent: number;
            /**
             * Format: int64
             * @description Least time between two upstream calls.
             */
            min_interval_ms: number;
            /**
             * @description What MULTi in a release name means on this indexer: language codes, `$original` for the title's
             *     own. Empty when not set.
             */
            multi_languages: string[];
            name: string;
            /** Format: int64 */
            priority: number;
            protocol: components["schemas"]["Protocol"];
            /**
             * Format: int64
             * @description The saved proxy this indexer goes through (`/proxies`); `null` = direct.
             */
            proxy_id?: number | null;
            /**
             * Format: int64
             * @description Upstream queries allowed per UTC day; `null` = unlimited.
             */
            queries_per_day?: number | null;
            /**
             * Format: int64
             * @description Upstream queries and grabs spent today (UTC).
             */
            queries_today: number;
            /**
             * @description What `queries_per_day` and `grabs_per_day` count over: `day` (the UTC calendar day), `rolling` (the
             *     last 24 hours) or `hour` (the current UTC hour).
             */
            queries_unit: string;
            /**
             * Format: int64
             * @description Queries and grabs spent in the unit's window (the same as the `_today` figures for `day`).
             */
            queries_used: number;
            /** @description What the indexer says about its own limits, when it does. */
            reported: components["schemas"]["ReportedOut"];
            /**
             * Format: int64
             * @description RSS feeds an *arr polled in the last 3 hours: what the prefetch keeps fresh.
             */
            rss_feeds: number;
            /**
             * Format: int64
             * @description Minutes between predatarr's own fetches of the RSS feeds the *arr poll; `null` = off.
             */
            rss_prefetch_minutes?: number | null;
            /** @description `ok`, `degraded` (backing off) or `disabled` (the indexer refused the key). */
            state: string;
            /** Format: int64 */
            timeout_s: number;
            /** Format: int64 */
            updated_at: number;
            /** @description Let the limits the indexer reports itself apply when stricter. */
            use_reported_limits: boolean;
        };
        IndexerOutcome: {
            /** Format: int64 */
            failed: number;
            /**
             * Format: double
             * @description `fixed` over grabs that ended and were judged (`unverified` ones left out); `null` while none.
             */
            fix_rate?: number | null;
            /**
             * Format: int64
             * @description Imported, and the item then met its target.
             */
            fixed: number;
            /** Format: int64 */
            grabs: number;
            indexer: string;
            /**
             * Format: int64
             * @description Imported, but the item still violates its target.
             */
            no_fix: number;
            /**
             * Format: int64
             * @description Still downloading or waiting for import.
             */
            pending: number;
            /**
             * Format: int64
             * @description Never imported within the import timeout.
             */
            stalled: number;
            /**
             * Format: int64
             * @description Imported, but the file could not be judged yet (e.g. the *arr has not analysed it): neither a
             *     fix nor a failure until a later read can tell.
             */
            unverified: number;
        };
        IndexerOverlapOut: {
            /**
             * Format: int64
             * @description Releases another indexer offered too.
             */
            elsewhere: number;
            enabled: boolean;
            /**
             * Format: int64
             * @description Downloads of a hunt that fixed their item.
             */
            fixed: number;
            /**
             * Format: int64
             * @description Of those, releases no other indexer offered.
             */
            fixed_only_here: number;
            /**
             * Format: int64
             * @description Releases the *arr downloaded from this indexer.
             */
            grabs: number;
            /** Format: int64 */
            id: number;
            name: string;
            /**
             * Format: int64
             * @description Of those, releases no other indexer offered in the same answer.
             */
            only_here: number;
            /**
             * Format: int64
             * @description Releases no kept answer named, so who else had them is not known.
             */
            unknown: number;
            /** @description The other indexers that had the most of these downloads too, at most three. */
            with: components["schemas"]["OverlapWithOut"][];
        };
        IndexerProgress: {
            /**
             * @description Why it stopped early or gave nothing: `not_supported`, `timeout`, or the request log's codes
             *     (`indexer_rate_limited`, `indexer_backing_off`, `indexer_disabled`, …).
             */
            error?: string | null;
            /** Format: int64 */
            id: number;
            /** @description The search stopped at its page or release cap while the indexer had more. */
            more: boolean;
            /**
             * Format: int64
             * @description How long this indexer has been working, milliseconds.
             */
            ms: number;
            name: string;
            /**
             * @description `hit`, `miss`, `coalesced` or `stale` for the last page that came; `null` before one did.
             *     `cache` throughout a cache-only search.
             */
            origin?: string | null;
            /**
             * Format: int32
             * @description Pages fetched; in a cache-only search, cached answers read.
             */
            pages: number;
            /** @description `usenet` or `torrent`. */
            protocol: string;
            releases: number;
            /**
             * Format: int64
             * @description What the indexer says it has for the query.
             */
            reported_total?: number | null;
            state: components["schemas"]["IndexerState"];
        };
        /**
         * @description Where one indexer stands within a search.
         * @enum {string}
         */
        IndexerState: "waiting" | "running" | "done" | "failed" | "skipped";
        IndexerStatsOut: {
            /** Format: int64 */
            answers: number;
            by_kind: components["schemas"]["KindStatsOut"][];
            /** Format: int64 */
            cache_hits: number;
            /** @description One entry per day (or hour) in the range, oldest first, the current one last. */
            days: components["schemas"]["StatsDayOut"][];
            /** Format: int64 */
            empty_answers: number;
            enabled: boolean;
            /** @description Failed calls by reason, most frequent first. */
            errors: components["schemas"]["ErrorCountOut"][];
            /**
             * @description The completeness check of Usenet grabs (spec §5.8) over the range, counted per UTC day (an
             *     hourly range counts the days it touches).
             */
            grab_check: components["schemas"]["GrabCheckOut"];
            /** Format: int64 */
            grabs: number;
            /**
             * Format: int64
             * @description Grabs refused for this indexer's download limit that another linked indexer served
             *     (spec §5.9), counted per UTC day like `grab_check`.
             */
            grabs_elsewhere: number;
            /** Format: int64 */
            id: number;
            last_error?: string | null;
            /** Format: int64 */
            last_ok_at?: number | null;
            /** @description Response times of the successful searches. */
            latency: components["schemas"]["LatencyOut"];
            /** @description The indexer's 24-hour limits as its answers suggest, over the last `limit_days`. */
            limits: components["schemas"]["IndexerLimitsOut"];
            name: string;
            protocol: components["schemas"]["Protocol"];
            /**
             * Format: int64
             * @description Totals over the range, from the usage counters.
             */
            queries: number;
            /**
             * Format: int64
             * @description Releases in successful RSS and search answers, how many such answers, and how many were empty.
             */
            results: number;
            /** Format: int64 */
            searches_failed: number;
            /**
             * Format: int64
             * @description Upstream searches (caps, RSS, search) that worked and that failed.
             */
            searches_ok: number;
            /** Format: int64 */
            stale_served: number;
            /** @description `ok`, `degraded` or `disabled`, now. */
            state: string;
        };
        IndexerTest: {
            allow_http?: boolean;
            /** @description Omit to test with the stored key of `indexer_id` (same URL and API path, and no new proxy under `allow_http`). */
            api_key?: string | null;
            api_path?: string;
            base_url: string;
            /** @description Test under Sonarr's name or predatarr's own; omit to use the choice stored for `indexer_id`. */
            identify_as_sonarr?: boolean | null;
            /** Format: int64 */
            indexer_id?: number | null;
            /**
             * Format: int64
             * @description Test through this saved proxy, `null` directly; omit to use the one stored for `indexer_id`.
             */
            proxy_id?: number | null;
            /** Format: int64 */
            timeout_s?: number;
        };
        IndexerTestResult: {
            caps?: components["schemas"]["CapsOut"] | null;
            code?: string | null;
            message?: string | null;
            ok: boolean;
        };
        InstanceCreate: {
            allow_http?: boolean;
            /** @description Write-only; never returned. */
            api_key: string;
            base_url: string;
            enabled?: boolean;
            kind: components["schemas"]["ArrKind"];
            name: string;
            /** @description Partial settings over the defaults. */
            settings?: Record<string, never> | null;
        };
        InstanceFacet: {
            /** Format: int64 */
            count: number;
            /** Format: int64 */
            id: number;
            /** @description `radarr` or `sonarr`. */
            kind: string;
            name: string;
        };
        InstanceForecast: {
            check?: components["schemas"]["ForecastCheck"] | null;
            /**
             * Format: int32
             * @description The longest wait after searches in a row that brought nothing (`cooldown_max`); `null` while
             *     waits do not grow (SPEC §5.4).
             */
            cooldown_max_secs?: number | null;
            /**
             * Format: int32
             * @description Seconds an item waits after a search.
             */
            cooldown_secs: number;
            /**
             * Format: int64
             * @description Of those, items waiting out their cooldown now.
             */
            cooling: number;
            estimate: components["schemas"]["ForecastEstimate"];
            held: components["schemas"]["ForecastHeld"];
            /** Format: int64 */
            instance_id: number;
            /**
             * Format: double
             * @description Items one search covers, measured.
             */
            items_per_search: number;
            /**
             * Format: int64
             * @description Of those, items without a file.
             */
            missing: number;
            name: string;
            /**
             * Format: int64
             * @description Of those, items no search has covered yet.
             */
            never_searched: number;
            /**
             * Format: double
             * @description New findings on a usual day.
             */
            new_per_day: number;
            /**
             * Format: int64
             * @description Findings below target or without a file.
             */
            open: number;
            /**
             * Format: double
             * @description Findings fixed per day other than by hunts.
             */
            other_fixes_per_day: number;
            /**
             * Format: int64
             * @description The busiest of the last 14 days.
             */
            peak_per_day: number;
            /**
             * Format: double
             * @description Searches per day, averaged over the last 7 days.
             */
            recent_per_day: number;
            scenarios: components["schemas"]["ForecastScenario"][];
            /**
             * Format: double
             * @description Items searched per finding a hunt fixed. `null` on too few fixes.
             */
            searches_per_fix?: number | null;
            /**
             * Format: int64
             * @description Those a search would go out for, in cooldown or not.
             */
            waiting: number;
        };
        InstanceOut: {
            allow_http: boolean;
            /** @description The API key itself is never returned. */
            api_key_set: boolean;
            /**
             * Format: int64
             * @description With `paused_reason` `auth_failed`: when predatarr tries the key again (Unix seconds; 1 h,
             *     6 h, then 24 h after each refusal in a row). `null`: at the worker's next pass.
             */
            auth_retry_at?: number | null;
            base_url: string;
            /** @description The Bazarr connection used for subtitles, if any. */
            bazarr: components["schemas"]["BazarrOut"];
            /** Format: int64 */
            created_at: number;
            enabled: boolean;
            /** @description The *arr's own health checks, counted (docs/specs/arr-health.md §6). */
            health: components["schemas"]["HealthSummary"];
            hunt: components["schemas"]["HuntStatus"];
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            items: number;
            kind: components["schemas"]["ArrKind"];
            last_sync: components["schemas"]["LastSync"];
            name: string;
            paused_reason?: string | null;
            run: components["schemas"]["RunState"];
            settings: components["schemas"]["InstanceSettings"];
            setup_change?: components["schemas"]["SetupChange"] | null;
            /** Format: int64 */
            updated_at: number;
            version?: string | null;
        };
        InstancePatch: {
            allow_http?: boolean | null;
            api_key?: string | null;
            /** @description Changing the URL requires sending `api_key` again. */
            base_url?: string | null;
            enabled?: boolean | null;
            name?: string | null;
            settings?: Record<string, never> | null;
        };
        InstanceSettings: {
            /**
             * @description Allow sending a saved NZB or a search result to this instance through its release push
             *     (docs/specs/nzb-library.md, "Sending a release on"). Off: it bypasses the *arr choosing.
             * @default false
             */
            allow_release_push: boolean;
            /**
             * Format: int32
             * @description Missing items searched per cycle (0 – 100; 0 disables).
             * @default 5
             */
            batch_missing: number;
            /**
             * Format: int32
             * @description Quality/audio/subtitle items searched per cycle (0 – 100; 0 disables).
             * @default 5
             */
            batch_upgrade: number;
            /**
             * Format: int32
             * @description Items per cycle asked of Bazarr when `subtitle_fix` is `bazarr` (0 – 50; 0 disables).
             * @default 5
             */
            bazarr_batch: number;
            /**
             * Format: int32
             * @description Items asked of Bazarr per 24 hours (1 – 1 000). Subtitle providers have download limits.
             * @default 50
             */
            bazarr_daily_cap: number;
            /**
             * Format: int32
             * @description Seconds to wait for Bazarr to fetch a subtitle before giving up (60 – 3 600).
             * @default 600
             */
            bazarr_wait: number;
            /**
             * @description Read the audio languages of a Usenet release before the *arr gets it, and refuse one that
             *     surely lacks what its item wants (opt-in; docs/specs/indexer-proxy.md §5.8.1).
             * @default false
             */
            check_grab_audio: boolean;
            /**
             * @description Hold automatic searches back while the download client linked to the instance (its queue is
             *     read, queue-automation §5.10) is paused or out of disk space. Without a linked client it does
             *     nothing; linking one is the opt-in.
             * @default true
             */
            client_gate: boolean;
            /**
             * @description Each search in a row that brought nothing doubles the wait after the next one, up to
             *     `cooldown_max` (SPEC §5.4). Off: every search waits `item_cooldown`.
             * @default true
             */
            cooldown_growth: boolean;
            /**
             * Format: int32
             * @description The longest a growing wait gets, in seconds (1 d – 365 d). At or below `item_cooldown` the
             *     wait does not grow.
             * @default 5184000
             */
            cooldown_max: number;
            /**
             * Format: int32
             * @description Seconds between hunt cycles (300 – 86 400).
             * @default 900
             */
            cycle_interval: number;
            /**
             * Format: int32
             * @default 200
             */
            daily_search_cap: number;
            /**
             * Format: int32
             * @description Upgrades (quality, audio, subtitle) the cycle may search for per 24 hours
             *     (1 – 10 000). Missing items and manual hunts don't count.
             * @default 50
             */
            daily_upgrade_cap: number;
            /**
             * @description Also set the user's default delay profile, for items without an assignment tag.
             * @default false
             */
            delay_default_profile: boolean;
            /**
             * Format: int32
             * @description Minutes the *arr waits before grabbing a release in another language (1 – 10 080).
             * @default 360
             */
            delay_minutes: number;
            /**
             * @description Delay profiles (docs/specs/arr-delay-profiles.md). A restore keeps the local mode.
             * @default off
             */
            delay_mode: components["schemas"]["ArrWriteMode"];
            /**
             * @description Also hold them back while the *arr says no download client works (the same list, §4): a grab
             *     would have nowhere to go, and the item would be charged an attempt for it.
             * @default true
             */
            download_client_gate: boolean;
            /**
             * Format: int32
             * @description Titles looked up per day that no hunt may ever search, unmonitored ones first (0 – 1 000;
             *     0 disables). Each one costs indexer queries.
             * @default 48
             */
            dub_checks_per_day: number;
            /**
             * @description Whether an audio upgrade no release exists for stays out of the hunt.
             * @default on
             */
            dub_mode: components["schemas"]["DubMode"];
            /**
             * Format: int32
             * @description Seconds a "none found" lasts after the last search that counted (0 = for ever).
             * @default 5184000
             */
            dub_retry_after: number;
            /**
             * Format: int32
             * @description Days with a working search that did not bring a language before it counts as none found
             *     (1 – 30).
             * @default 3
             */
            dub_search_days: number;
            /**
             * Format: int32
             * @description Seconds before an exhausted item is retried (0 = never).
             * @default 2592000
             */
            exhausted_retry_after: number;
            /**
             * @description Release filter (docs/specs/release-filter.md): drop releases the instance would reject anyway.
             * @default off
             */
            filter_mode: components["schemas"]["FilterMode"];
            /**
             * @description Judge an RSS release that surely names one library item by that item's profile (and a
             *     movie's file) instead of by every profile in use. `log`: only record what that would remove
             *     as well. Needs language titles, and `filter_mode` still decides whether anything is removed.
             * @default log
             */
            filter_rss_items: components["schemas"]["FilterMode"];
            /**
             * @description Also drop releases that are surely no upgrade of the item's file (hides them from
             *     interactive searches too).
             * @default true
             */
            filter_upgrades: boolean;
            /**
             * @description Switch "Upgrades Allowed" on in the profiles that want a language.
             * @default false
             */
            formats_allow_upgrades: boolean;
            /**
             * @description Language custom formats (docs/specs/arr-language-formats.md). A restore keeps the local mode.
             * @default off
             */
            formats_mode: components["schemas"]["ArrWriteMode"];
            /**
             * @description Radarr: set a profile's language to Any where it would reject the wanted language.
             * @default true
             */
            formats_profile_language_any: boolean;
            /**
             * @description Raise a profile's "Upgrade Until Custom Format Score" to the score of its targets' weakest
             *     preferred alternative when it is lower.
             * @default true
             */
            formats_raise_cutoff: boolean;
            /**
             * Format: int32
             * @description The score of the most wanted language's format in the profiles that want it (1 – 100 000);
             *     each language ranked below it in the target gets a tenth of the one above.
             * @default 1000
             */
            formats_score: number;
            /**
             * Format: int32
             * @description Seconds between full library syncs (3 600 – 604 800).
             * @default 86400
             */
            full_sync_interval: number;
            /**
             * @description Hold automatic searches back while the *arr's health list says it cannot search
             *     (docs/specs/arr-health.md §4).
             * @default true
             */
            health_gate: boolean;
            /**
             * Format: int32
             * @default 20
             */
            hourly_search_cap: number;
            /**
             * Format: int32
             * @default 4
             */
            http_concurrency: number;
            /** @default true */
            hunt_audio: boolean;
            /**
             * @description Search upgrades by how likely a search is to fix them, from what past searches of the season,
             *     the series and titles of the same target and original language brought (SPEC §5.2.1).
             * @default true
             */
            hunt_by_chance: boolean;
            /** @default true */
            hunt_missing: boolean;
            /** @default true */
            hunt_quality: boolean;
            /**
             * @description Master switch for hunting: off, predatarr sends no searches, rescans or subtitle fetches
             *     for this instance, automatic or manual. Syncing and the queue are unaffected.
             * @default true
             */
            hunting_enabled: boolean;
            /**
             * @description Also hold them back while the *arr says it cannot import (a root folder or mount missing, a
             *     remote path mapping that does not fit, completed download handling off; §4). Off: one
             *     missing root folder of several would stop all hunting.
             * @default false
             */
            import_gate: boolean;
            /**
             * Format: int32
             * @description Seconds a grab may take to import before the hunt counts as stalled.
             * @default 172800
             */
            import_timeout: number;
            /**
             * Format: int32
             * @description Seconds an item waits after a search (3 600 – 31 536 000).
             * @default 604800
             */
            item_cooldown: number;
            /**
             * Format: int32
             * @description Percent of a day's automatic searches kept for long shots, upgrades less than half as likely
             *     as the average (0 – 100; 0 never searches them, 100 sets no limit). Needs `hunt_by_chance`.
             * @default 20
             */
            long_shot_share: number;
            /**
             * Format: int32
             * @description Days that group stays out (1 – 365).
             * @default 30
             */
            loop_block_days: number;
            /**
             * @description After an upgrade loop, leave the releases of the group behind it out for that title (spec
             *     indexer-proxy §5.10). On unless switched off (migration 0120 switched it on everywhere).
             * @default true
             */
            loop_block_group: boolean;
            /**
             * Format: int32
             * @description Imports without a fix after which an item counts as an upgrade loop and is no longer hunted
             *     (0 – 20; 0 = never).
             * @default 3
             */
            loop_imports: number;
            /**
             * Format: int32
             * @description Seconds before an item in an upgrade loop is hunted again (0 = never).
             * @default 5184000
             */
            loop_retry_after: number;
            /**
             * Format: int32
             * @default 3
             */
            max_attempts: number;
            /**
             * Format: int32
             * @description Skip a cycle while the *arr queue holds at least this many items (0 disables).
             * @default 10
             */
            max_queue: number;
            /**
             * Format: int32
             * @description Skip a cycle while the *arr queue still has this many GiB to download (0 disables;
             *     0 – 100 000). Counts bytes, where `max_queue` counts entries.
             * @default 0
             */
            max_queue_gb: number;
            /** @default true */
            monitored_only: boolean;
            /** @default least_recently_searched */
            order: components["schemas"]["Order"];
            /**
             * Format: int32
             * @description Approved imports and removals run per scan (1 – 1 000); the rest wait for the next scan.
             * @default 10
             */
            queue_actions_per_scan: number;
            /**
             * Format: int32
             * @description Seconds a finished download waits for the *arr to import it before
             *     predatarr steps in (3 600 – 2 592 000).
             * @default 21600
             */
            queue_blocked_after: number;
            /**
             * @description Blocklist the release when removing it, so it isn't grabbed again.
             * @default true
             */
            queue_blocklist: boolean;
            /**
             * Format: int32
             * @description Automatic imports and removals per 24 hours, all kinds together (1 – 1 000). Actions a
             *     person approved don't count.
             * @default 25
             */
            queue_daily_actions: number;
            /**
             * @description Import finished downloads the *arr would not, when they are verifiably better.
             * @default true
             */
            queue_import: boolean;
            /** @default off */
            queue_mode: components["schemas"]["QueueMode"];
            /**
             * @description How removals of failed downloads are decided.
             * @default inherit
             */
            queue_mode_failed: components["schemas"]["ReasonMode"];
            /**
             * @description How imports (`better_download`, `arr_upgrade`) are decided; `inherit` follows `queue_mode`.
             * @default inherit
             */
            queue_mode_import: components["schemas"]["ReasonMode"];
            /**
             * @description How removals of downloads that made no progress are decided.
             * @default inherit
             */
            queue_mode_no_progress: components["schemas"]["ReasonMode"];
            /**
             * @description How removals of finished downloads that are no upgrade are decided.
             * @default inherit
             */
            queue_mode_not_upgrade: components["schemas"]["ReasonMode"];
            /**
             * @description How removals of downloads in progress that would be no upgrade are decided.
             * @default inherit
             */
            queue_mode_pending_not_upgrade: components["schemas"]["ReasonMode"];
            /**
             * @description How removals of stalled downloads are decided.
             * @default inherit
             */
            queue_mode_stalled: components["schemas"]["ReasonMode"];
            /**
             * @description How removals of finished downloads that can't be imported are decided.
             * @default inherit
             */
            queue_mode_unimportable: components["schemas"]["ReasonMode"];
            /**
             * Format: int32
             * @description Seconds without progress before a download in the *arr queue is shown with a warning
             *     (3 600 – 2 592 000; 0 switches the warning off). Only warns: nothing is removed.
             * @default 21600
             */
            queue_no_progress_after: number;
            /**
             * Format: int32
             * @description Seconds without progress before such a download is removed (3 600 – 7 776 000).
             * @default 259200
             */
            queue_no_progress_remove_after: number;
            /**
             * @description Act on the *arr's own "Not an upgrade for existing … file(s)" at once, without waiting
             *     for `queue_blocked_after` or for predatarr's own comparison to agree, and always
             *     blocklist the release. Only with `queue_remove_not_upgrade`.
             * @default false
             */
            queue_not_upgrade_trust_arr: boolean;
            /**
             * @description Check downloads still in progress against the item's target and
             *     remove (and blocklist) the ones that would be no upgrade, before the
             *     data is fetched for nothing.
             * @default false
             */
            queue_precheck_downloads: boolean;
            /**
             * @description Remove downloads the download client reports as failed.
             * @default true
             */
            queue_remove_failed: boolean;
            /**
             * @description Also remove the download (and its data) from the download client.
             * @default true
             */
            queue_remove_from_client: boolean;
            /**
             * @description Remove downloads that made no progress for `queue_no_progress_remove_after` and are not
             *     yet counted as stalled (queued ones, or any when `queue_stalled_after` is longer).
             * @default false
             */
            queue_remove_no_progress: boolean;
            /**
             * @description Remove finished downloads the *arr calls no upgrade ("Not a Custom
             *     Format upgrade…") when predatarr finds them no better either.
             * @default true
             */
            queue_remove_not_upgrade: boolean;
            /**
             * @description Remove downloads that made no progress for `queue_stalled_after`.
             * @default true
             */
            queue_remove_stalled: boolean;
            /**
             * @description Remove finished downloads the *arr won't import and that are not better.
             * @default false
             */
            queue_remove_unimportable: boolean;
            /**
             * Format: int32
             * @description Seconds without progress before a download counts as stalled (3 600 – 2 592 000).
             * @default 86400
             */
            queue_stalled_after: number;
            /**
             * @description When the *arr's setup changes (a quality profile, custom format, indexer or download
             *     client), give the exhausted and looping items another chance at once. Off for instances that
             *     existed when it came; on for new ones.
             * @default true
             */
            rearm_on_config_change: boolean;
            /**
             * @description Refuse a grab that surely cannot improve its item before any bytes are fetched (opt-in;
             *     docs/specs/queue-automation.md §11). Off: the *arr gets every release it asks for.
             * @default false
             */
            refuse_no_upgrade_grabs: boolean;
            /**
             * Format: int32
             * @description Seconds a release check stays valid (3 600 – 2 592 000).
             * @default 259200
             */
            release_check_valid_for: number;
            /**
             * Format: double
             * @default 0.5
             */
            season_pack_threshold: number;
            /**
             * @description Sonarr: search the episodes of a series that mostly meets its target before others, so
             *     the last English or Japanese episodes of an otherwise German series are fixed first.
             * @default true
             */
            series_stragglers_first: boolean;
            /** @default true */
            skip_unreleased: boolean;
            /** @default report */
            subtitle_fix: components["schemas"]["SubtitleFix"];
            /**
             * @description Local language titles (docs/specs/language-titles.md): master switch. Off changes nothing.
             * @default false
             */
            titles_enabled: boolean;
            /**
             * @description Also search by the item's titles in `titles_languages`, not only by id.
             * @default true
             */
            titles_expand: boolean;
            /**
             * @description Read titles from the IMDb dataset (one weekly bulk download).
             * @default true
             */
            titles_imdb: boolean;
            /**
             * @description Languages to keep titles in, as ISO 639-1 codes (`GET /titles/languages` lists them):
             *     at least one, each once.
             * @default [
             *       "en"
             *     ]
             */
            titles_languages: string[];
            /**
             * Format: int32
             * @description Text searches added to an id search (0 – 6).
             * @default 3
             */
            titles_max_extra_queries: number;
            /**
             * @description What to do with releases named by a title in one of `titles_languages`.
             * @default log
             */
            titles_rewrite: components["schemas"]["TitleRewrite"];
            /**
             * @description Look up what IMDb lacks on Wikidata (sends public ids of unresolved items).
             * @default false
             */
            titles_wikidata: boolean;
            /**
             * @description Let a fresh release check (SPEC §6.4) steer the cycle: items where no
             *     fixing release was found are skipped, items with one go first.
             * @default true
             */
            use_release_checks: boolean;
            /**
             * Format: int32
             * @description Days the window starts on: bit 0 Monday … bit 6 Sunday (1 – 127).
             * @default 127
             */
            window_days: number;
            /**
             * Format: int32
             * @description Window end, minutes after local midnight (0 – 1 439). Earlier than the
             *     start means the window runs past midnight; equal to it is invalid.
             * @default 1380
             */
            window_end: number;
            /**
             * @description Whether the window below allows hunting, forbids it, or is ignored.
             * @default always
             */
            window_mode: components["schemas"]["WindowMode"];
            /**
             * Format: int32
             * @description Window start, minutes after local midnight (0 – 1 439).
             * @default 1080
             */
            window_start: number;
            /**
             * @description The time zone the window is in, as an IANA name (`Europe/Berlin`); it follows daylight
             *     saving time. Empty: `window_utc_offset` counts instead.
             * @default
             */
            window_time_zone: string;
            /**
             * Format: int32
             * @description Local time as a fixed offset from UTC in minutes (-720 – 840), used without a
             *     `window_time_zone`. It does not follow daylight saving time.
             * @default 0
             */
            window_utc_offset: number;
        };
        InstanceStats: {
            /** Format: int64 */
            blocked: number;
            /** Format: int64 */
            instance_id: number;
            /** @description Actionable (violation or missing) items per kind. */
            kinds: {
                [key: string]: number;
            };
            statuses: {
                [key: string]: number;
            };
            /** Format: int64 */
            total: number;
        };
        Integrity: {
            /** @description What SQLite reported, at most 10 lines; empty when `ok`. */
            messages: string[];
            ok: boolean;
            /** Format: int64 */
            ran_at: number;
            /** Format: int64 */
            took_ms: number;
        };
        Inventory: {
            blocked: number;
            items: components["schemas"]["InventoryItem"][];
            portable: number;
        };
        InventoryIn: {
            allow_http?: boolean;
            /** @description Prowlarr's API key. Used once, never stored. */
            api_key: string;
            /** @description Prowlarr's address, e.g. `http://prowlarr:9696`. */
            url: string;
        };
        InventoryItem: {
            /** @description predatarr already has an indexer with this name. */
            already_added: boolean;
            api_path?: string | null;
            base_url?: string | null;
            /** @description Prowlarr has it switched on. */
            enabled: boolean;
            /** @description Prowlarr's implementation: `Newznab`, `Torznab`, `Cardigann` or a native name. */
            implementation: string;
            name: string;
            /** @description A generic Newznab/Torznab indexer predatarr can proxy once you give it the API key. */
            portable: boolean;
            /** @description `usenet` or `torrent`. */
            protocol: string;
            /** @description Why it can't move: `cardigann`, `rss` or `native`. */
            reason?: string | null;
        };
        /** @enum {string} */
        ItemAction: "ignore" | "unignore" | "hunt" | "reset" | "rescan";
        ItemActions: {
            action: components["schemas"]["ItemAction"];
            /** @description 1–1000 item ids. */
            item_ids: number[];
            /** @description `ignore` only: at most 200 characters. */
            reason?: string | null;
            /**
             * Format: int64
             * @description `ignore` only: Unix seconds to ignore until; omit for "forever".
             */
            until?: number | null;
        };
        ItemDetail: {
            /** Format: int64 */
            added_at?: number | null;
            /** Format: int64 */
            air_date?: number | null;
            /** @description The language set in predatarr for audio without a language tag (SPEC §4.4.1). */
            audio_language: components["schemas"]["AudioLanguageState"];
            file?: components["schemas"]["FileEvidence"] | null;
            /** @description How to make a blocked finding fixable. */
            fix?: string | null;
            hunt: components["schemas"]["HuntInfo"];
            item: components["schemas"]["ItemSummary"];
            original_language: components["schemas"]["LanguageInfo"];
            /** @description The original language set in predatarr for the movie or series, over what the *arr reports. */
            original_override?: string | null;
            /** @description "Is a fix out there?": the last release check and whether one is running. */
            release_check: components["schemas"]["ReleaseCheckState"];
            series_ignore?: components["schemas"]["SeriesIgnoreOut"] | null;
            tags: string[];
            target?: components["schemas"]["TargetRef"] | null;
            /** @description The evaluation, recomputed now. */
            trace: components["schemas"]["Trace"];
            upgrade_loop?: components["schemas"]["UpgradeLoop"] | null;
            waiver?: components["schemas"]["WaiverOut"] | null;
            warnings: string[];
        };
        ItemPage: {
            items: components["schemas"]["ItemSummary"][];
            /** @description Pass as `cursor` for the next page; absent on the last page. */
            next_cursor?: string | null;
        };
        ItemSummary: {
            /** Format: int64 */
            attempts: number;
            audio: string[];
            blocked_reason?: string | null;
            /** Format: int64 */
            cf_score?: number | null;
            /** Format: int64 */
            episode?: number | null;
            episode_title?: string | null;
            has_poster: boolean;
            hunt_state: string;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            ignored_until?: number | null;
            inferred: boolean;
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            kinds: string[];
            /** Format: int64 */
            last_searched_at?: number | null;
            /** @description `movie` or `episode`. */
            media: string;
            monitored: boolean;
            quality?: string | null;
            release_check?: components["schemas"]["RowCheck"] | null;
            /** Format: int64 */
            season?: number | null;
            /** Format: int64 */
            series_arr_id?: number | null;
            status: string;
            subs_embedded: string[];
            subs_external: string[];
            title: string;
            /** @description Kinds a waiver took off the finding (SPEC §4.4): `quality`, `audio`, `subtitle`. */
            waived: string[];
            /** Format: int64 */
            year?: number | null;
        };
        JobOut: {
            /** @description `POST /system/jobs/{id}/run` starts it now. */
            can_run: boolean;
            /**
             * @description Stable id: `backup`, `retention`, `integrity`, `discovery`, `sync:<instance id>`,
             *     `hunt:<instance id>` or `indexer-sync:<instance id>`.
             */
            id: string;
            /** @description A fixed code, never an upstream error text. */
            last_error?: string | null;
            /** @description `null` when it has not run since the data was created. */
            last_ok?: boolean | null;
            /** Format: int64 */
            last_run_at?: number | null;
            /** Format: int64 */
            next_run_at?: number | null;
            running: boolean;
            /** @description The instance it belongs to. */
            subject?: string | null;
            title: string;
        };
        /** @description An NZB a manual search fetched and predatarr kept. */
        KeptNzb: {
            /**
             * Format: int64
             * @description Files the NZB lists.
             */
            files: number;
            /** @description The pictures the manual search loaded from it, in the NZB's order, as the cache holds them. */
            images: components["schemas"]["ReleaseImage"][];
            /** @description The indexer it came from. */
            indexer: string;
            /** Format: int64 */
            indexer_id: number;
            /**
             * Format: int64
             * @description When it was fetched, Unix seconds.
             */
            kept_at: number;
            /** @description What the release is known by: 64 hex digits. */
            key: string;
            /**
             * Format: int64
             * @description The NZB Library entry holding the same NZB, when it was saved.
             */
            library_id?: number | null;
            /** @description The release's title, without a key at its end. */
            name: string;
            /**
             * Format: int64
             * @description Size of the NZB itself, in bytes.
             */
            nzb_bytes: number;
            /**
             * Format: int64
             * @description What those files take on Usenet, in bytes.
             */
            posted_bytes: number;
        };
        /**
         * @description What can be notified about. Each channel picks its own.
         * @enum {string}
         */
        Kind: "items_exhausted" | "items_fixed" | "queue_action" | "usenet_paused" | "usenet_back" | "backup_failed" | "login_locked" | "discovery_proposed" | "queue_no_progress" | "integrity_failed" | "disk_low" | "library_rotted" | "instance_paused" | "instance_back" | "indexer_disabled" | "arr_health_gate" | "library_held" | "certificate_expiring" | "download_client_held" | "account_expiring";
        KindStatsOut: {
            /** Format: int64 */
            failed: number;
            /** @description `caps`, `rss`, `search` or `grab` (a release file download). */
            kind: string;
            latency: components["schemas"]["LatencyOut"];
            /**
             * Format: int64
             * @description Upstream calls that worked, and that failed.
             */
            ok: number;
        };
        KindTime: {
            /** Format: int64 */
            count: number;
            /** @description `missing`, `quality`, `audio` or `subtitle`. */
            kind: string;
            /** Format: int64 */
            median_secs: number;
        };
        LangTrace: {
            result: components["schemas"]["Tri"];
            /** @description Human-readable evidence: `track ger`, `release name`, `external Movie.de.srt`… */
            via?: string | null;
            /** @description What the rule asked for: `deu`, or `$original` / `$original=eng`. */
            want: string;
        };
        LanguageInfo: {
            code?: string | null;
            name?: string | null;
            /** @description What the *arr reported. */
            raw?: string | null;
        };
        LanguageOut: {
            code: string;
            name: string;
        };
        LastRun: {
            /** Format: int64 */
            finished_at?: number | null;
            outcome?: string | null;
            report?: components["schemas"]["RunReport"] | null;
            /** Format: int64 */
            started_at: number;
        };
        LastSync: {
            /** Format: int64 */
            at?: number | null;
            error?: string | null;
            ok?: boolean | null;
            report?: components["schemas"]["SyncReport"] | null;
        };
        /** @description Response times of successful calls, in milliseconds; `null` when there were none. */
        LatencyOut: {
            /** Format: int64 */
            avg_ms?: number | null;
            /** Format: int64 */
            max_ms?: number | null;
            /**
             * Format: int64
             * @description Estimated from a histogram, within the bucket the value falls in.
             */
            p50_ms?: number | null;
            /** Format: int64 */
            p95_ms?: number | null;
        };
        LibraryDetail: components["schemas"]["LibraryEntry"] & {
            alternate_titles: string[];
            /** @description The title's page in the *arr. */
            arr_url?: string | null;
            certification?: string | null;
            collection?: string | null;
            /** Format: int64 */
            digital_release?: number | null;
            /** @description Newest season first, then by episode number. Empty for a movie. */
            episodes: components["schemas"]["LibraryEpisode"][];
            files: components["schemas"]["FileDetail"][];
            /** Format: int64 */
            first_aired?: number | null;
            /**
             * Format: int64
             * @description When this was last read from the *arr: the last full sync, or a read of this title alone.
             */
            fresh_at?: number | null;
            imdb_id?: string | null;
            /** Format: int64 */
            in_cinemas?: number | null;
            /** @description `radarr` or `sonarr`. */
            instance_kind: string;
            /**
             * Format: int64
             * @description A movie's findings item and its status.
             */
            item_id?: number | null;
            item_status?: string | null;
            /** Format: int64 */
            last_aired?: number | null;
            /** Format: int64 */
            next_airing?: number | null;
            original_language?: string | null;
            /** @description The original language set in predatarr, which the evaluation uses instead. */
            original_override?: string | null;
            original_title?: string | null;
            overview?: string | null;
            path?: string | null;
            /** Format: int64 */
            physical_release?: number | null;
            quality_profile?: components["schemas"]["NamedRef"] | null;
            ratings: components["schemas"]["RatingInfo"][];
            /** Format: int64 */
            runtime?: number | null;
            seasons: components["schemas"]["SeasonInfo"][];
            series_type?: string | null;
            /** @description Radarr's studio or Sonarr's network. */
            studio?: string | null;
            tags: components["schemas"]["NamedRef"][];
            /**
             * @description The targets its movie or episodes are judged by: more than one when episodes differ, none
             *     when no target is assigned.
             */
            targets: components["schemas"]["NamedRef"][];
            /** Format: int64 */
            tmdb_id?: number | null;
            /** Format: int64 */
            tvdb_id?: number | null;
            website?: string | null;
            youtube_trailer_id?: string | null;
        };
        /** @description One title of the grid. */
        LibraryEntry: {
            /** Format: int64 */
            added_at?: number | null;
            /** Format: int64 */
            arr_id: number;
            /**
             * Format: int64
             * @description Files on disk.
             */
            file_count: number;
            genres: string[];
            /** Format: int64 */
            id: number;
            /**
             * @description Version of each cached cover (`poster`, `fanart`, `banner`, `clearlogo`) the title has; pass
             *     it as `v` to the image URL so the browser keeps it until it changes.
             */
            images: {
                [key: string]: string;
            };
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            /** @description `movie` or `series`. */
            media: string;
            monitored: boolean;
            /** Format: int64 */
            quality_profile_id?: number | null;
            /** Format: double */
            rating?: number | null;
            /** Format: int64 */
            released_at?: number | null;
            /** Format: int64 */
            size_on_disk: number;
            status?: string | null;
            title: string;
            /**
             * Format: int64
             * @description Files the *arr wants: 1 for a monitored movie, a series' monitored episodes that aired.
             */
            wanted_count: number;
            /** Format: int64 */
            year?: number | null;
        };
        /** @description An episode of a series, as the hunt last read it. */
        LibraryEpisode: {
            /** Format: int64 */
            air_date?: number | null;
            /** Format: int64 */
            arr_id: number;
            /** Format: int64 */
            episode: number;
            /**
             * Format: int64
             * @description The episode file's id in `files`, if it has one.
             */
            file_id?: number | null;
            /**
             * Format: int64
             * @description The findings' item id.
             */
            item_id: number;
            monitored: boolean;
            quality?: string | null;
            /** Format: int64 */
            season: number;
            /** @description The finding: excluded, ignored, missing, violation, unknown, ok. */
            status?: string | null;
            title?: string | null;
        };
        /** @description What the grid's filters offer, counted over the whole library. */
        LibraryFacets: {
            /** @description Most titles first. */
            genres: components["schemas"]["FacetCount"][];
            instances: components["schemas"]["InstanceFacet"][];
            /**
             * Format: int64
             * @description Monitored titles missing a wanted file.
             */
            missing: number;
            /** Format: int64 */
            monitored: number;
            /** Format: int64 */
            movies: number;
            profiles: components["schemas"]["ProfileFacet"][];
            /** Format: int64 */
            series: number;
            statuses: components["schemas"]["FacetCount"][];
            /** Format: int64 */
            total: number;
        };
        LibraryFormats: {
            instances: components["schemas"]["FormatCounts"][];
            total: components["schemas"]["FormatCounts"];
        };
        LibraryPage: {
            items: components["schemas"]["LibraryEntry"][];
            /** Format: int64 */
            offset: number;
            /**
             * Format: int64
             * @description Titles that match the filter in all.
             */
            total: number;
        };
        LinkIn: {
            /** @description Newznab category ids the instance may search; empty = all of the indexer's. */
            categories?: number[];
            enable_auto?: boolean;
            enable_interactive?: boolean;
            enable_rss?: boolean;
            enabled?: boolean;
            /**
             * Format: int64
             * @description 0–1000, torrent indexers only.
             */
            min_seeders?: number;
            /**
             * Format: int64
             * @description 1–50; omit to use the indexer's priority.
             */
            priority?: number | null;
            /** @description Up to 10 tag labels: lowercase letters, digits and hyphens. */
            tags?: string[];
            /** @description Let language titles add text searches here, if the instance has them on. */
            titles_expand?: boolean;
        };
        LinkOut: {
            /**
             * Format: int64
             * @description The *arr's id of the entry sync created, if any.
             */
            arr_indexer_id?: number | null;
            /** @description Empty = every category. */
            categories: number[];
            enable_auto: boolean;
            enable_interactive: boolean;
            enable_rss: boolean;
            enabled: boolean;
            /** Format: int64 */
            indexer_id: number;
            /** Format: int64 */
            instance_id: number;
            /** @description Why the last sync of this link failed (the *arr's reason, without keys). */
            last_sync_error?: string | null;
            /** Format: int64 */
            last_synced_at?: number | null;
            /**
             * Format: int64
             * @description Torrent indexers only.
             */
            min_seeders: number;
            /**
             * Format: int64
             * @description Overrides the indexer's priority in this instance.
             */
            priority?: number | null;
            /**
             * @description Path of this one indexer under predatarr's origin (API path `/api`). Sync gives the *arr the
             *     combined entry of the indexer's protocol instead (`/torznab/<instance>/torrent` or `usenet`).
             */
            proxy_path: string;
            /** @description Tag labels the synced entry carries (created in the instance when missing). */
            tags: string[];
            /** @description Language titles may add text searches here, if the instance has them on. */
            titles_expand: boolean;
        };
        ListStatus: {
            /** Format: int64 */
            changed_at: number;
            /** Format: int64 */
            entries: number;
            /** Format: int64 */
            fetched_at: number;
            loaded: boolean;
            name: string;
            /** @description Content unchanged for 30 days: upstream may have stopped updating. */
            stale: boolean;
        };
        /** @description A moment in the list of all of them. */
        ListedMoment: {
            /** Format: int64 */
            at_ms: number;
            /**
             * Format: int64
             * @description When it was saved, Unix seconds.
             */
            created_at: number;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            library_id: number;
            /** @description The library entry's name. */
            name: string;
            note: string;
            /** @description The poster's version, when the entry has one: pass it as `v` to the poster route. */
            poster_version?: string | null;
            /** @description Which video of the release, when it holds more than one. */
            video?: string | null;
        };
        LoadImagesIn: {
            /** @description 1 to 100 releases. */
            releases: components["schemas"]["ImageRelease"][];
        };
        LogEntry: {
            fields: Record<string, never>;
            /** @description `error`, `warn`, `info`, `debug` or `trace`. */
            level: string;
            message: string;
            /**
             * Format: int64
             * @description Increasing sequence number; pass as `after` to get newer entries.
             */
            seq: number;
            target: string;
            /**
             * Format: int64
             * @description Unix milliseconds.
             */
            ts: number;
        };
        LogLevel: {
            /** @description Whether a filter set here is in force. */
            changed: boolean;
            /** @description `PREDATARR_LOG`: what predatarr returns to after a restart. */
            default: string;
            /** @description What is in force: the filter set here, else `default`. */
            filter: string;
        };
        LoginRequest: {
            password: string;
            username: string;
        };
        LookupAddIn: {
            /** Format: int64 */
            instance_id: number;
            minimum_availability?: components["schemas"]["MinimumAvailability"] | null;
            monitor?: components["schemas"]["Monitor"] | null;
            /** Format: int64 */
            quality_profile_id: number;
            /** @description A root folder of the instance, as `GET /discovery/{radarr|sonarr}/{id}/options` lists it. */
            root_folder: string;
            /** @description Ask the instance to search for the title right after adding it. */
            search_on_add?: boolean;
            /** @description Series: one folder per season. Default on. */
            season_folder?: boolean | null;
            /** @description Series: `standard`, `anime` or `daily`. */
            series_type?: components["schemas"]["AddSeriesType"];
            /** @description Tag labels (`a-z`, `0-9`, `-`; at most 5); missing ones are created. */
            tags?: string[];
            /**
             * Format: int64
             * @description A film's TMDB id (Radarr instances).
             */
            tmdb_id?: number | null;
            /**
             * Format: int64
             * @description A series' TVDB id (Sonarr instances).
             */
            tvdb_id?: number | null;
        };
        LookupAddOut: {
            /** @description False: the instance had the title already, and nothing was added. */
            added: boolean;
            /** Format: int64 */
            arr_id: number;
            /**
             * Format: int64
             * @description The id of the title's page in predatarr's library, once synced (a moment after adding).
             */
            library_id?: number | null;
        };
        /** @description One instance's view of a title. */
        LookupInstance: {
            /**
             * Format: int64
             * @description The title's id in this instance when it is in its library already.
             */
            arr_id?: number | null;
            /** Format: int64 */
            instance_id: number;
            /**
             * Format: int64
             * @description The id of its page in predatarr's library, once the library has synced it.
             */
            library_id?: number | null;
            name: string;
        };
        LookupOut: {
            /** @description How many enabled instances were asked. */
            asked: number;
            /** @description Instances that could not answer; the rest still did. */
            problems: components["schemas"]["LookupProblem"][];
            results: components["schemas"]["LookupTitle"][];
        };
        LookupProblem: {
            code: string;
            /** Format: int64 */
            instance_id: number;
            name: string;
        };
        LookupSearchIn: {
            /**
             * Format: int64
             * @description The title's id in that instance (`LookupInstance::arr_id`).
             */
            arr_id: number;
            /** Format: int64 */
            instance_id: number;
        };
        LookupTitle: {
            genres: string[];
            imdb_id?: string | null;
            /** @description Every enabled instance of this kind, with whether it has the title. */
            instances: components["schemas"]["LookupInstance"][];
            /** @description `movie` or `series`. */
            kind: string;
            overview?: string | null;
            /** @description A poster address on a fixed image host; `GET /lookup/cover?u=` serves it. */
            poster?: string | null;
            /**
             * Format: double
             * @description 0–10.
             */
            rating?: number | null;
            /**
             * Format: int64
             * @description Minutes.
             */
            runtime?: number | null;
            /**
             * Format: int64
             * @description Regular seasons of a series.
             */
            seasons?: number | null;
            status?: string | null;
            /** @description A film's studio or a series' network. */
            studio?: string | null;
            title: string;
            /** Format: int64 */
            tmdb_id?: number | null;
            /** Format: int64 */
            tvdb_id?: number | null;
            /** Format: int64 */
            year?: number | null;
        };
        /** @description One import that did not fix the item. */
        LoopImport: {
            /** @description Audio languages of the imported file (ISO 639-2); `None` when the *arr had no mediaInfo. */
            audio?: string[] | null;
            /** Format: int64 */
            grabbed_at: number;
            /** Format: int64 */
            imported_at: number;
            indexer: string;
            /** @description What the item still lacked after it: `missing`, `quality`, `audio`, `subtitle`. */
            kinds: string[];
            release?: string | null;
            release_group?: string | null;
        };
        MappingOut: {
            confidence: components["schemas"]["Confidence"];
            /** Format: int64 */
            season?: number | null;
            /**
             * Format: int64
             * @description TMDB movie id (movies only).
             */
            tmdb_id?: number | null;
            /** Format: int64 */
            tvdb_id?: number | null;
            via: string;
        };
        Match: {
            /**
             * @description ISO 3166-1 alpha-2 codes; empty = any country.
             * @default [
             *       "JP"
             *     ]
             */
            countries: string[];
            /**
             * @description 1–5 of TV, TV_SHORT, ONA, OVA, SPECIAL (Sonarr rules), or exactly MOVIE (Radarr rules).
             * @default [
             *       "TV",
             *       "ONA"
             *     ]
             */
            formats: components["schemas"]["Format"][];
            /**
             * @default {
             *       "exclude_any": [],
             *       "include_any": []
             *     }
             */
            genres: components["schemas"]["IncExc"];
            /**
             * @description Original languages by name; empty = any, and an unknown one passes.
             * @default []
             */
            languages: string[];
            /**
             * Format: int32
             * @description Minimum episode count; unknown counts pass.
             * @default null
             */
            min_episodes: number | null;
            /**
             * Format: int32
             * @description Minimum AniList popularity (list entries) for new shows.
             * @default 0
             */
            min_popularity: number;
            /** @default library_only */
            sequels: components["schemas"]["SequelMode"];
            /**
             * @description Source material (AniList `MediaSource`, e.g. `MANGA`); for series, TVmaze's show type.
             * @default {
             *       "exclude_any": [],
             *       "include_any": []
             *     }
             */
            sources: components["schemas"]["IncExc"];
            /**
             * @default {
             *       "exclude_any": [],
             *       "include_any": [],
             *       "min_rank": 60
             *     }
             */
            tags: components["schemas"]["TagFilter"];
            /**
             * @description Case-insensitive plain substrings matched against every title.
             * @default []
             */
            title_exclude: string[];
        };
        MatchIn: {
            /** Format: int64 */
            instance_id: number;
            /**
             * Format: int64
             * @description Match as an id search for this item would (only it may be renamed to).
             */
            media_id?: number | null;
            release_title: string;
        };
        MatchOut: {
            item_title?: string | null;
            /** @description The key the release matched under. */
            key?: string | null;
            /** Format: int64 */
            media_id?: number | null;
            /** @description Why a match was refused: `ambiguous`, `other_item`, `year_mismatch`, `year_missing` or `season_title`. */
            reason?: string | null;
            renamed?: string | null;
            /** @description `none`, `own` (already the title the *arr expects), `rename` or `skipped`. */
            result: string;
            /** @description What the proxy would do with this instance's current setting. */
            rewrite: components["schemas"]["TitleRewrite"];
        };
        Me: {
            kind: components["schemas"]["PrincipalKind"];
            name: string;
            role: components["schemas"]["Role"];
        };
        MediaServerIn: {
            /** @description Allow an `http://` address (a server on your own network). Off: https only. */
            allow_http?: boolean;
            config?: components["schemas"]["ServerConfig"] | null;
            enabled?: boolean;
            kind: components["schemas"]["ServerKind"];
            name: string;
        };
        MediaServerOut: {
            allow_http: boolean;
            /** Format: int64 */
            created_at: number;
            enabled: boolean;
            /** Format: int64 */
            id: number;
            kind: components["schemas"]["ServerKind"];
            /** @description The last round's failure code, until one goes through. */
            last_error?: string | null;
            /** Format: int64 */
            last_error_at?: number | null;
            /** Format: int64 */
            last_ok_at?: number | null;
            name: string;
            /** Format: int64 */
            not_found: number;
            /**
             * Format: int64
             * @description Titles it was told to refresh, and titles it did not know.
             */
            refreshed: number;
            /** @description The host it is reached at, without port, path or key. */
            summary: string;
            /** Format: int64 */
            updated_at: number;
        };
        MediaServerTest: {
            code?: string | null;
            /** @description What happened, in words that are safe to show. */
            message: string;
            ok: boolean;
        };
        /**
         * @description When Radarr considers an added movie available (Radarr `MovieStatusType`).
         * @enum {string}
         */
        MinimumAvailability: "announced" | "inCinemas" | "released";
        /** @description A moment in the video that plays. */
        Moment: {
            /**
             * Format: int64
             * @description Milliseconds into the video.
             */
            at_ms: number;
            /** Format: int64 */
            id: number;
            /** @description Empty when none was typed. */
            note: string;
        };
        MomentIn: {
            /**
             * Format: int64
             * @description Milliseconds into the video, within its length.
             */
            at_ms: number;
            /** @description At most 200 characters, no control characters; may be empty. */
            note?: string;
        };
        MomentNote: {
            /** @description At most 200 characters, no control characters; may be empty. */
            note: string;
        };
        /** @description Where a moment is, for a player on its way there. */
        MomentPlace: {
            /** Format: int64 */
            at_ms: number;
            /** Format: int64 */
            library_id: number;
            /** @description The release holds no other video. */
            only_video: boolean;
            /** @description The `resume_key` of its video: the one to play in a release that holds several. */
            resume_key: string;
        };
        /**
         * @description Sonarr `MonitorTypes` a rule may use when adding a series.
         * @enum {string}
         */
        Monitor: "future" | "all" | "firstSeason" | "latestSeason" | "none";
        /**
         * @description What each source says a movie's TMDB movie id is. Kometa's list has no
         *     TMDB field, so it never answers here.
         */
        MovieEvidence: {
            /**
             * Format: int64
             * @description Only when ARM calls the entry a `MOVIE`: for shows its `themoviedb` is a TV id.
             * @default null
             */
            arm: number | null;
            /**
             * Format: int64
             * @description Only when the entry names exactly one TMDB movie.
             * @default null
             */
            fribb: number | null;
            /**
             * Format: int64
             * @default null
             */
            manual: number | null;
        };
        /** @enum {string} */
        MovieRule: "none" | "year";
        MovieSuggestion: {
            in_library: boolean;
            title: string;
            /** Format: int64 */
            tmdb_id: number;
            /** Format: int64 */
            year?: number | null;
        };
        NamedRef: {
            /** Format: int64 */
            id: number;
            name: string;
        };
        /** @description Something in the file that is missing here and needs a secret to be created. */
        NeededSecret: {
            /** @description `instance` (an API key), `indexer` (an API key) or `usenet_provider` (a password). */
            kind: string;
            name: string;
        };
        NotifyTestResult: {
            code?: string | null;
            /** @description What happened, in words that are safe to show. */
            message: string;
            ok: boolean;
        };
        /** @description A selection of the library, deleted in one step. */
        NzbDeleteMany: {
            /** @description Ids of saved NZBs, 5000 at most. */
            entries: number[];
            /** @description Ids of folders, 1000 at most. The NZBs in them go to Unsorted unless `entries` names them. */
            folders: number[];
        };
        NzbEntry: {
            /**
             * Format: int64
             * @description Days since then.
             */
            age_days?: number | null;
            /** @description The last availability check: `ok`, `partial` (some articles gone) or `expired`; absent if never checked. */
            availability?: string | null;
            /** @description A provider states how many days it keeps, and this NZB is older: it has probably expired. */
            beyond_retention: boolean;
            /**
             * Format: int64
             * @description Articles asked about at the last check, and how many of them were gone.
             */
            checked_articles: number;
            /** Format: int64 */
            checked_at?: number | null;
            /** Format: int64 */
            files: number;
            /** Format: int64 */
            folder_id: number;
            /** Format: int64 */
            id: number;
            /** @description The indexer it came from, as it was named then. */
            indexer?: string | null;
            /** Format: int64 */
            last_played_at?: number | null;
            /** Format: int64 */
            missing_articles: number;
            name: string;
            /**
             * Format: int64
             * @description What the NZB file itself weighs.
             */
            nzb_bytes: number;
            offline?: components["schemas"]["OfflineCopy"] | null;
            /**
             * Format: int64
             * @description When the oldest file of the NZB was posted (its own `date`), Unix seconds, when known.
             */
            posted_at?: number | null;
            /**
             * Format: int64
             * @description What the release weighs on Usenet.
             */
            posted_bytes: number;
            /** @description The poster's version, when there is one: pass it as `v` to the poster route. */
            poster_version?: string | null;
            /** Format: int64 */
            saved_at: number;
        };
        NzbFolder: {
            /** @description A name of the icon library, when one was picked. */
            icon?: string | null;
            /** Format: int64 */
            id: number;
            /** @description The uploaded image's version, when there is one: pass it as `v` to the image route. */
            image_version?: string | null;
            /** @description This is Unsorted, where a saved NZB lands. It stays at the top and cannot be deleted. */
            is_default: boolean;
            name: string;
            /**
             * Format: int64
             * @description The folder it sits in; `null` at the top.
             */
            parent_id?: number | null;
        };
        NzbFolderCreate: {
            /** @description 1–255 characters after trimming, no control characters. */
            name: string;
            /**
             * Format: int64
             * @description The folder to create it in; `null` for the top.
             */
            parent_id?: number | null;
        };
        NzbFolderIcon: {
            /** @description A name of the icon library: up to 64 ASCII letters and digits. */
            icon: string;
        };
        NzbFolderMove: {
            /**
             * Format: int64
             * @description The folder to move it into; `null` for the top.
             */
            parent_id?: number | null;
        };
        NzbImageUpload: {
            /** @description The file, in hex: PNG, JPEG, GIF or WebP, 1 MiB at most. */
            data: string;
        };
        NzbMove: {
            /** Format: int64 */
            folder_id: number;
        };
        /** @description A selection of the library, moved in one step. */
        NzbMoveMany: {
            /** @description Ids of saved NZBs, 5000 at most. */
            entries: number[];
            /** @description Ids of folders, 1000 at most. Each goes with all it holds. */
            folders: number[];
            /**
             * Format: int64
             * @description The folder they go into; `null` for the top, which takes folders only.
             */
            target?: number | null;
        };
        NzbRename: {
            /** @description 1–255 characters after trimming, no control characters. */
            name: string;
        };
        NzbSuggestApply: {
            folders: boolean;
            /** @description The entries the user chose from the preview. */
            ids: number[];
            movie_folders?: components["schemas"]["MovieRule"] | null;
            posters: boolean;
            rename: boolean;
        };
        NzbSuggestPreview: {
            items: components["schemas"]["NzbSuggestion"][];
            /** @description Folders that would be created. */
            new_folders: number;
            /** @description Entries read as a movie or a series, whatever would change. */
            recognised: number;
        };
        NzbSuggestRequest: {
            /** @description The entries to look at; leave out for every entry (up to 5000). */
            ids?: number[] | null;
            movie_folders?: components["schemas"]["MovieRule"] | null;
        };
        NzbSuggestResult: {
            folders_created: number;
            moved: number;
            posters: number;
            renamed: number;
            /** @description Changes that could not be made (a full library of folders, a cover that is not there). */
            skipped: number;
        };
        NzbSuggestion: {
            /**
             * Format: int64
             * @description That folder's id when it exists already; `null` means it is created on apply.
             */
            folder_id?: number | null;
            /** @description The folder to move it to, only for an entry still in Unsorted. */
            folder_name?: string | null;
            /** Format: int64 */
            id: number;
            /** @description `movie`, `series`, or `unknown` (nothing is proposed for those). */
            kind: string;
            /** @description The name now. */
            name: string;
            /**
             * Format: int64
             * @description The Library title whose cover would become the poster (the entry has none yet).
             */
            poster_title_id?: number | null;
            /** @description The clean name, only when it differs from the name now. */
            suggested_name?: string | null;
        };
        /** @description An entry's download to this server. */
        OfflineCopy: {
            /**
             * Format: int64
             * @description What the copy takes on disk.
             */
            bytes: number;
            /** Format: int64 */
            done: number;
            /**
             * @description With `failed`: `disk_full`, `write_failed`, `no_provider`, `providers_unavailable`,
             *     `unreadable` or `files_missing`.
             */
            error?: string | null;
            /** Format: int64 */
            missing: number;
            /** @description `queued`, `downloading`, `done` or `failed`. */
            state: string;
            /**
             * Format: int64
             * @description Articles of the NZB, how many are handled, and how many no provider had.
             */
            total: number;
        };
        /** @enum {string} */
        Order: "least_recently_searched" | "random" | "newest" | "oldest";
        OriginalLanguageIn: {
            /** @description A language code (`deu`, `ja`, `German`…), or `null` to go back to what the *arr reports. */
            language?: string | null;
        };
        OriginalLanguageOut: {
            /** @description The language set here, if any. */
            language?: string | null;
            /** @description The movie (`movie`) or the whole series (`series`) it applies to. */
            scope: string;
        };
        OutcomeSummary: {
            /**
             * Format: int64
             * @description Findings fixed in the range (not counting those a rule change cleared).
             */
            fixed: number;
            /**
             * Format: int64
             * @description Of those, fixed by a predatarr hunt (search, grab, import).
             */
            fixed_by_hunt: number;
            /**
             * Format: int64
             * @description Fixed by importing a download from the *arr queue.
             */
            fixed_by_queue: number;
            /**
             * Format: int64
             * @description Fixed by a subtitle download through Bazarr.
             */
            fixed_by_subtitle: number;
            /**
             * Format: int64
             * @description Fixed some other way (the *arr's own searches, manual imports …).
             */
            fixed_elsewhere: number;
            /**
             * Format: int64
             * @description Findings still open now, whatever the range.
             */
            open_now: number;
            /**
             * Format: int64
             * @description Findings that appeared in the range.
             */
            opened: number;
            /**
             * Format: int64
             * @description Findings a rule change cleared in the range (target, assignment, setting or *arr profile
             *     edits): no longer flagged, but not fixed, so left out of `fixed` and the time to fix.
             */
            reassessed: number;
            /**
             * Format: int64
             * @description Search units spent in the range.
             */
            searches: number;
            /**
             * Format: double
             * @description Search units per finding a hunt fixed; `null` while none was.
             */
            searches_per_hunt_fix?: number | null;
        };
        OutcomesOut: {
            /** Format: int64 */
            days: number;
            indexers: components["schemas"]["IndexerOutcome"][];
            /**
             * Format: int64
             * @description When recording began (Unix seconds); nothing earlier can be reported. `null` before the first finding.
             */
            recorded_since?: number | null;
            summary: components["schemas"]["OutcomeSummary"];
            targets: components["schemas"]["TargetOutcome"][];
            time_to_fix: components["schemas"]["TimeToFix"];
        };
        OverlapOut: {
            /** Format: int64 */
            days: number;
            indexers: components["schemas"]["IndexerOverlapOut"][];
            /**
             * Format: int64
             * @description When the first download on record was made (unix seconds); `null` while there is none.
             *     Later than the start of the range means the range is not covered whole.
             */
            since?: number | null;
        };
        OverlapWithOut: {
            /**
             * Format: int64
             * @description Downloads of the row's indexer this one offered too.
             */
            grabs: number;
            /** Format: int64 */
            indexer_id: number;
            /** @description `null` for an indexer deleted since. */
            name?: string | null;
        };
        /** @description What was read from one title; every field is `None`/empty when the title does not say. */
        ParsedRelease: {
            /** @description The best audio named: `atmos`, `truehd`, `dts-hd`, `dts`, `ddp`, `ac3`, `aac`, `flac`, `opus`, `mp3`. */
            audio?: string | null;
            /** @description `h264`, `h265`, `av1`, `xvid`, `mpeg2`, `vc1`. */
            codec?: string | null;
            /** Format: int32 */
            episode?: number | null;
            /** @description `proper`, `repack`, `internal`, `3d`, `sample`, `extended` … */
            flags: string[];
            /** @description The release group (after the last dash). */
            group?: string | null;
            /** @description `dv`, `hdr10+`, `hdr10`, `hdr`, `hlg`. */
            hdr?: string | null;
            /** @description Lower-case language words found: `german`, `french`, `multi`, `vostfr` … */
            languages: string[];
            /**
             * Format: int32
             * @description Lines of vertical resolution: 480, 576, 720, 1080 or 2160.
             */
            resolution?: number | null;
            /** Format: int32 */
            season?: number | null;
            /** @description A whole season (`S01` without an episode). */
            season_pack: boolean;
            /** @description `bluray`, `remux`, `web-dl`, `webrip`, `hdtv`, `dvd`, `cam`, `telesync`, `vhs` … */
            source?: string | null;
            /** Format: int32 */
            year?: number | null;
        };
        /** @description One kind of data and what it takes. */
        Part: {
            /**
             * Format: int64
             * @description What the part takes on disk, indexes included.
             */
            bytes: number;
            /**
             * Format: int64
             * @description The size the byte limit counts, when that differs from `bytes` (cached answers count their
             *     own size, not the pages around them).
             */
            counted_bytes?: number | null;
            id: string;
            label: string;
            /** @description The limit in words, with how it is changed; `No limit of its own.` when there is none. */
            limit: string;
            /**
             * Format: int64
             * @description The limit in bytes, if there is one.
             */
            limit_bytes?: number | null;
            /**
             * Format: int64
             * @description The limit in rows or entries, if there is one.
             */
            limit_rows?: number | null;
            /** @description `database` (inside the database file) or `files` (on the data volume, beside it). */
            place: string;
            /**
             * Format: int64
             * @description Rows of the part's main table; `null` for files.
             */
            rows?: number | null;
            /** @description What is stored here, one sentence. */
            what: string;
            /** @description What happens when the limit (or the disk) is reached. */
            when_full: string;
        };
        /** @description A date where month and day may be unknown ("2027", "Jan 2027"). */
        PartialDate: {
            /** Format: int32 */
            day?: number | null;
            /** Format: int32 */
            month?: number | null;
            /** Format: int32 */
            year?: number | null;
        };
        /** @description What `navigator.credentials.create()` needs. Binary values are base64url without padding. */
        PasskeyCreateOptions: {
            /** @description COSE algorithm numbers, most wanted first. */
            algorithms: number[];
            challenge: string;
            /** @description Credential ids this user has already: the authenticator must not make a second one. */
            exclude: string[];
            rp: components["schemas"]["PasskeyRp"];
            /** Format: int64 */
            timeout_ms: number;
            user: components["schemas"]["PasskeyUser"];
        };
        /** @description What `navigator.credentials.get()` needs: no user and no credential is named. */
        PasskeyGetOptions: {
            /** @description Base64url. */
            challenge: string;
            rp_id: string;
            /** Format: int64 */
            timeout_ms: number;
        };
        PasskeyLogin: {
            /** @description `response.authenticatorData`, base64url. */
            authenticator_data: string;
            /** @description `response.clientDataJSON`, base64url. */
            client_data_json: string;
            /** @description The credential's `rawId`, base64url. */
            credential_id: string;
            /** @description `response.signature`, base64url. */
            signature: string;
            /** @description `response.userHandle`, base64url, when the authenticator sent one. */
            user_handle?: string | null;
        };
        PasskeyOptionsRequest: {
            /** @description The code from the authenticator app or a recovery code: needed with two-factor sign-in on. */
            code?: string | null;
            password: string;
        };
        PasskeyOut: {
            /** @description `ES256`, `EdDSA` or `RS256`. */
            algorithm: string;
            /** @description The authenticator keeps it somewhere besides the device (a synced passkey). */
            backed_up: boolean;
            /** Format: int64 */
            created_at: number;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            last_used_at?: number | null;
            name: string;
            /** @description The site name it was made for; it signs in only when predatarr is opened under this name. */
            rp_id: string;
        };
        PasskeyRegister: {
            /** @description `response.attestationObject`, base64url. */
            attestation_object: string;
            /** @description `response.clientDataJSON` of the new credential, base64url. */
            client_data_json: string;
            /** @description What to call it in the list, 1–64 characters. */
            name: string;
        };
        PasskeyRename: {
            name: string;
        };
        PasskeyRp: {
            id: string;
            name: string;
        };
        PasskeyUser: {
            /** @description The user handle, base64url. */
            id: string;
            name: string;
        };
        PasswordChange: {
            current_password: string;
            new_password: string;
        };
        /** @description How many proposals wait for a decision. */
        PendingOut: {
            /**
             * Format: int64
             * @description Downloads that made no progress for the instance's warning time (`queue_no_progress_after`).
             */
            no_progress: number;
            /** Format: int64 */
            proposed: number;
        };
        /** @description What shows from `start_ms` (on the player's clock): its pictures, none to clear the screen. */
        PictureCue: {
            /**
             * Format: int64
             * @description Absent: until the next cue.
             */
            end_ms?: number | null;
            /** Format: int32 */
            frame_height: number;
            /** Format: int32 */
            frame_width: number;
            pictures: components["schemas"]["PicturePlace"][];
            /** Format: int64 */
            start_ms: number;
        };
        /** @description One picture of an image subtitle, placed on a frame of the cue's size. */
        PicturePlace: {
            /** Format: int32 */
            height: number;
            /** @description The picture as a `data:image/png;base64,…` URL. */
            src: string;
            /** Format: int32 */
            width: number;
            /** Format: int32 */
            x: number;
            /** Format: int32 */
            y: number;
        };
        PictureSegmentOut: {
            /** @description False when the pictures could not be had in time: ask again. */
            complete: boolean;
            cues: components["schemas"]["PictureCue"][];
            /**
             * Format: int64
             * @description The stretch of the film this answer covers, in milliseconds.
             */
            from_ms: number;
            /** Format: int64 */
            to_ms: number;
        };
        /**
         * @description Where a release's quality stands in a profile, for the explain view.
         * @enum {string}
         */
        Placement: "allowed" | "not_allowed" | "not_listed" | "unknown";
        Plan: {
            /** @enum {string} */
            kind: "add_series";
            /** Format: int64 */
            tvdb_id: number;
        } | {
            /** @enum {string} */
            kind: "monitor_season";
            /** Format: int64 */
            season: number;
            /** Format: int64 */
            series_id: number;
            /** Format: int64 */
            tvdb_id: number;
        } | {
            /** @enum {string} */
            kind: "ensure_new_items";
            /** Format: int64 */
            series_id: number;
            /** Format: int64 */
            tvdb_id: number;
        } | {
            /** @enum {string} */
            kind: "add_movie";
            /** Format: int64 */
            tmdb_id: number;
        };
        PlannedAction: {
            /** @description `create`, `update` or `delete`. */
            action: string;
            /**
             * Format: int64
             * @description The *arr's id of the entry (update, delete).
             */
            arr_id?: number | null;
            /**
             * @description The protocol of the combined entry (`torrent` or `usenet`); empty for an old per-indexer
             *     entry that a combined one replaces or that is no longer wanted.
             */
            entry: string;
            /** @description The indexers the entry stands for (create, update). */
            indexer_ids: number[];
            name: string;
        };
        Position: {
            /**
             * Format: int64
             * @description The release's length in seconds as the player last reported it; 0 if unknown.
             */
            duration: number;
            /**
             * Format: int64
             * @description Seconds into the release. 0: nothing to resume, it was finished or started over.
             */
            seconds: number;
            /**
             * Format: int64
             * @description When it was saved, Unix seconds; 0 if it never was.
             */
            updated_at: number;
            /** @description Marked watched, by hand or by passing nine tenths of it. */
            watched: boolean;
        };
        PositionIn: {
            /**
             * Format: int64
             * @description The release's length in seconds. With it, passing nine tenths marks the release watched.
             */
            duration?: number | null;
            /**
             * Format: int64
             * @description The library entry being watched, to show progress there. Ignored when there is no such entry.
             */
            library?: number | null;
            /**
             * Format: int64
             * @description Seconds into the release; 0 clears it on every device. Absent: keep the saved place (a
             *     watched mark from a list read earlier must not put back a place saved since).
             */
            seconds?: number | null;
            /** @description Mark it watched or not by hand. Absent: leave the mark as it is. */
            watched?: boolean | null;
        };
        PreflightReport: {
            /**
             * Format: int64
             * @description Items with an audio violation whose file is a PROPER or REPACK the *arr will not replace
             *     with a first release of the same quality (the warning `propers_preferred` when above 0).
             */
            held_by_revision: number;
            /** @description False until the first successful sync. */
            loaded: boolean;
            rows: components["schemas"]["PreflightRow"][];
            /** @description Instance-level warnings, e.g. `extras_not_imported`. */
            warnings: string[];
        };
        PreflightRow: {
            /** Format: int64 */
            cutoff_format_score: number;
            /** @description What to change in the *arr to fix this row. */
            fix?: string | null;
            /**
             * Format: int64
             * @description Items on this profile.
             */
            items: number;
            language: string;
            /** @description Custom formats in the profile that score this language above 0. */
            language_formats: string[];
            language_name: string;
            ok: boolean;
            /** Format: int64 */
            profile_id: number;
            profile_name: string;
            reason?: string | null;
            upgrade_allowed: boolean;
        };
        /** @description A prequel-walk hit: which AniList entry mapped, and to what. */
        PrequelAnswer: {
            /** Format: int64 */
            anilist_id: number;
            /** Format: int64 */
            season?: number | null;
            /** Format: int64 */
            tvdb_id: number;
        };
        /** @description The file: `{"format":"predatarr-target-preset","version":1,"targets":[…]}`. */
        PresetFile: {
            format: string;
            targets: components["schemas"]["TargetDef"][];
            /** Format: int32 */
            version: number;
        };
        /** @description The difference between a target's stored and its new definition, over the items that use it. */
        PreviewChange: {
            /** @description Need fixing both ways, but for another reason. */
            changed: number;
            /** @description Need fixing now, and no longer would. */
            cleared: number;
            /** @description Items that use the target (of the instance previewed). */
            items: number;
            /** @description Need fixing with the new definition, and do not now. */
            new_findings: number;
            /** @description Up to 25 new findings, then up to 25 cleared ones. */
            samples: components["schemas"]["PreviewFlip"][];
            /**
             * @description Searches one round over the new findings costs, at most: a season counts once where the hunt
             *     would search it as a whole. What a profile blocks is not taken off.
             */
            searches_added: number;
            /** @description The same for the findings that go. */
            searches_saved: number;
        };
        PreviewFlip: {
            after: components["schemas"]["Status"];
            audio: string[];
            before: components["schemas"]["Status"];
            /** Format: int64 */
            episode?: number | null;
            /** Format: int64 */
            item_id: number;
            /** @description What needs fixing: with the new definition for a new finding, with the old for a cleared one. */
            kinds: string[];
            /** Format: int64 */
            season?: number | null;
            title: string;
        };
        PreviewOut: {
            change?: components["schemas"]["PreviewChange"] | null;
            kinds: components["schemas"]["Count"][];
            /** @description Up to 50 items, violations first. */
            samples: components["schemas"]["PreviewSample"][];
            statuses: components["schemas"]["Count"][];
            /** @description Items whose status unclear subtitle data alone decides (`undetermined_subtitles`). */
            subs_unclear: number;
            total: number;
        };
        PreviewRequest: {
            definition: components["schemas"]["TargetDef"];
            /**
             * Format: int64
             * @description Limit the preview to one instance.
             */
            instance_id?: number | null;
            /**
             * Format: int64
             * @description The saved target being edited: the answer then says what the new definition changes for the
             *     items that use it (`change`).
             */
            target_id?: number | null;
        };
        PreviewSample: {
            audio: string[];
            /** Format: int64 */
            episode?: number | null;
            /** Format: int64 */
            instance_id: number;
            /** Format: int64 */
            item_id: number;
            kinds: string[];
            /** Format: int64 */
            season?: number | null;
            status: components["schemas"]["Status"];
            subtitles: string[];
            title: string;
        };
        /** @enum {string} */
        PrincipalKind: "user" | "api_key" | "proxy";
        Problem: {
            /** @description A fixed code or short reason, never an upstream error text. */
            detail?: string | null;
            /**
             * @description Stable code: `instance_paused`, `instance_sync_failed`, `indexer_failing`, `indexer_disabled`, `indexer_limited`,
             *     `usenet_provider_paused`, `disk_low`, `integrity_failed`, `backup_failed`, `arr_health_gate`, `library_held`,
             *     `certificate_expiring`, `download_client_held`, `unclean_stop`, `account_expiring`.
             */
            kind: string;
            /** @description The GUI page that deals with it, relative to the base path. */
            page: string;
            /** @description `error` needs a hand; `warning` may pass. */
            severity: string;
            /** @description The instance, indexer or provider concerned (a name the user gave it). */
            subject?: string | null;
        };
        /** @description One judging profile's answer. */
        ProfileAnswer: {
            /** Format: int64 */
            cutoff_format_score: number;
            /**
             * @description What could not be decided: `quality_unparsed`, `quality_not_listed`, `score`,
             *     `size_runtime`, `size_quality_not_listed`, `release_profile_indexer`, `release_profile_word`,
             *     `upgrade_release_quality`, `upgrade_file_quality`, `upgrade_revision`, `upgrade_score`.
             */
            doubts: string[];
            /** @description The formats this profile scores (non-zero), with their answer. */
            formats: components["schemas"]["FormatAnswer"][];
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            min_format_score: number;
            /** Format: int64 */
            min_upgrade_format_score: number;
            name: string;
            quality: components["schemas"]["Placement"];
            /** @description The rule that rejects the release for sure, if one does. */
            rule?: string | null;
            /** Format: int64 */
            score_high: number;
            /**
             * Format: int64
             * @description The custom-format score lies in `[score_low, score_high]`.
             */
            score_low: number;
            /** @description Kept, and some rule could not be decided. */
            unsure: boolean;
            upgrade_allowed: boolean;
        };
        ProfileChange: {
            /** @description What changes, e.g. `German Audio (predatarr): 0 → 1000`, `cutoffFormatScore: 0 → 1000`. */
            changes: string[];
            name: string;
            /** Format: int64 */
            profile_id: number;
        };
        ProfileFacet: {
            /** Format: int64 */
            count: number;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            instance_id: number;
            name: string;
        };
        PropersFix: {
            /** @description The value the dialog showed as current. */
            expected: string;
        };
        PropersOut: {
            /**
             * Format: int64
             * @description When predatarr last changed it, while Undo can still put it back.
             */
            changed_at?: number | null;
            /** @description `preferAndUpgrade`, `doNotUpgrade` or `doNotPrefer`; absent when the *arr does not say. */
            current?: string | null;
            /** @description Undo left the setting because someone changed it since. */
            left: boolean;
            /** @description What the fix would set; absent when nothing needs to change. */
            proposed?: string | null;
        };
        /** @enum {string} */
        Protocol: "usenet" | "torrent";
        ProviderIn: {
            /**
             * @description The last day the paid account works, `YYYY-MM-DD` (2000–2199): predatarr reminds 14 and 3 days
             *     before it and when it has passed. Omit or `null` for none.
             */
            account_ends_on?: string | null;
            /** @description Extra CA certificate (PEM, at most 64 KiB) for a server with a private certificate. */
            ca_pem?: string | null;
            enabled?: boolean;
            /** @description DNS name or IP address, no scheme, port or path. */
            host: string;
            /**
             * Format: int64
             * @description Connections predatarr may open, 1–100. Count the ones SABnzbd uses on the same account.
             */
            max_connections?: number;
            /** @description 1–64 characters. */
            name: string;
            /** @description 1–256 bytes. Write-only. */
            password: string;
            /**
             * Format: int64
             * @description Commands in flight per connection, 1–4.
             */
            pipeline_depth?: number;
            /**
             * Format: int64
             * @description TLS port, 1–65535 (default 563). Plain-text NNTP is not offered.
             */
            port?: number;
            /**
             * Format: int64
             * @description 0 = primary, 1 = backup.
             */
            priority?: number;
            username: string;
        };
        ProviderOut: {
            /** @description The last day the paid account works (`YYYY-MM-DD`), as typed; `null` = not stated. */
            account_ends_on?: string | null;
            /** Format: int64 */
            created_at: number;
            enabled: boolean;
            /** @description Whether an extra CA certificate is configured (the text is never returned). */
            has_ca: boolean;
            /** @description The password is never returned; this says whether one is stored. */
            has_password: boolean;
            host: string;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            max_connections: number;
            name: string;
            /** Format: int64 */
            pipeline_depth: number;
            /** Format: int64 */
            port: number;
            /**
             * Format: int64
             * @description 0 = primary, 1 = backup (only asked when the primaries lack an article).
             */
            priority: number;
            /**
             * Format: int64
             * @description Length of the quota's period in days.
             */
            quota_days: number;
            /**
             * Format: int64
             * @description Gigabytes the account allows per period; 0 = no quota. Set with `PUT .../quota`.
             */
            quota_gb: number;
            /**
             * Format: int64
             * @description Bytes counted in the current period when last stored (the live count is in the status).
             */
            quota_used_bytes: number;
            /**
             * Format: int64
             * @description Days of posts the provider keeps; 0 = not stated.
             */
            retention_days: number;
            /** Format: int64 */
            updated_at: number;
            username: string;
        };
        ProviderPatch: {
            /** @description A date (`YYYY-MM-DD`) sets the account's last day, `null` removes it, absent keeps it. */
            account_ends_on?: string | null;
            /** @description A PEM string sets the CA, `null` removes it, absent keeps it. */
            ca_pem?: string | null;
            enabled?: boolean | null;
            host?: string | null;
            /** Format: int64 */
            max_connections?: number | null;
            name?: string | null;
            /** @description Only sent when it changes; absent keeps the stored one. */
            password?: string | null;
            /** Format: int64 */
            pipeline_depth?: number | null;
            /** Format: int64 */
            port?: number | null;
            /** Format: int64 */
            priority?: number | null;
            username?: string | null;
        };
        /** @description One provider's pool right now. */
        ProviderStatus: {
            /** @description Asked only when the primaries lack an article. */
            backup: boolean;
            /** @description `closed` (working), `open` (not asked for now) or `half_open` (trying again). */
            breaker: string;
            /** Format: int64 */
            broken_returns: number;
            /** Format: int64 */
            dials_failed: number;
            /** Format: int64 */
            dials_ok: number;
            /**
             * Format: int64
             * @description While a "try later" answer holds back new connections: milliseconds left.
             */
            hold_ms?: number | null;
            idle: number;
            in_use: number;
            /**
             * Format: int64
             * @description When the last connection problem happened. Its text is in the log.
             */
            last_error_at?: number | null;
            max_connections: number;
            name: string;
            quota?: components["schemas"]["QuotaStatus"] | null;
            /**
             * Format: int64
             * @description While open: milliseconds until it is tried again.
             */
            retry_in_ms?: number | null;
            /**
             * Format: int64
             * @description How often it answered "try later".
             */
            throttled: number;
        };
        ProxyIn: {
            /**
             * Format: int64
             * @description For a VPN: another saved VPN that takes over while this one does not answer or has no
             *     internet. Omit to keep the stored choice; `null` for none.
             */
            backup_id?: number | null;
            /** @description Write-only. A VPN's `.conf` or `.ovpn` with its keys inline. Omit to keep the stored one. */
            config?: string | null;
            /** @description Needed for every type but a VPN, whose config names its server. */
            host?: string | null;
            name: string;
            /** @description Write-only. Omit to keep the stored one (with the same user); empty removes it. */
            password?: string | null;
            /** Format: int32 */
            port?: number | null;
            scheme: components["schemas"]["Scheme"];
            /** @description Omit or leave empty for a proxy without a login. */
            username?: string | null;
        };
        ProxyKeyOut: {
            /** @description Shown once. Enter it as the API key of the Torznab/Newznab indexer in the *arr. */
            proxy_key: string;
            /** Format: int64 */
            rotated_at: number;
        };
        ProxyKeyRotate: {
            /**
             * @description Only create a first key: when the instance has one already (a sync makes it when there is
             *     none), answer 409 `key_exists` and leave that key alone.
             */
            create_only?: boolean;
        };
        ProxyKeyStatus: {
            configured: boolean;
            /** Format: int64 */
            last_used_at?: number | null;
            /** Format: int64 */
            rotated_at?: number | null;
        };
        ProxyOut: {
            /**
             * Format: int64
             * @description How many VPNs this one is the backup of.
             */
            backup_for: number;
            /**
             * Format: int64
             * @description The saved VPN that takes over while this one does not answer or has no internet.
             */
            backup_id?: number | null;
            /** Format: int64 */
            created_at: number;
            /**
             * Format: int64
             * @description How many download clients go through it.
             */
            download_clients: number;
            has_password: boolean;
            host: string;
            /** Format: int64 */
            id: number;
            /**
             * Format: int64
             * @description How many indexers go through it.
             */
            indexers: number;
            /** @description The address the last test came out of. */
            last_exit_ip?: string | null;
            /** Format: int64 */
            last_test_at?: number | null;
            last_test_ok?: boolean | null;
            name: string;
            /**
             * Format: int64
             * @description How many notification channels go through it.
             */
            notify_channels: number;
            /** @description This VPN does not answer or has no internet, and what goes through it takes its backup now. */
            on_backup: boolean;
            /** Format: int64 */
            port: number;
            scheme: components["schemas"]["Scheme"];
            /** Format: int64 */
            updated_at: number;
            /** @description All Usenet traffic goes through it. */
            usenet: boolean;
            username?: string | null;
        };
        ProxyTest: {
            config?: string | null;
            host?: string | null;
            /**
             * Format: int64
             * @description Test this saved proxy as it is stored. With the other fields: their values, and its stored
             *     password where `password` is omitted.
             */
            id?: number | null;
            password?: string | null;
            /** Format: int32 */
            port?: number | null;
            scheme?: components["schemas"]["Scheme"] | null;
            username?: string | null;
        };
        ProxyTestResult: {
            code?: string | null;
            /** @description The address the world sees requests through this proxy come from. */
            exit_ip?: string | null;
            /** Format: int64 */
            latency_ms?: number | null;
            /** @description What happened, in words that are safe to show. */
            message: string;
            ok: boolean;
        };
        PurgeIn: {
            /** Format: int64 */
            indexer_id?: number | null;
            /** @description `caps`, `rss` or `search`. */
            kind?: string | null;
        };
        PurgeOut: {
            /** Format: int64 */
            removed: number;
        };
        QualityCount: {
            /** Format: int64 */
            items: number;
            /** @description As the *arr names it; what `quality` on `/items` matches. */
            name: string;
        };
        QualityInfo: {
            name: string;
            /**
             * Format: int32
             * @description Vertical resolution; 0 = unknown.
             */
            resolution: number;
            source: string;
        };
        QualityRule: {
            /**
             * @description Violation iff the file's custom-format score is below the quality profile's
             *     `cutoffFormatScore` (when that is above 0): the point where the *arr stops upgrading on
             *     custom formats.
             */
            meets_cutoff_score?: boolean;
            /**
             * Format: int64
             * @description Violation iff the file's custom-format score is below this (SPEC §4.1). Judged only for a
             *     file whose score the *arr reported.
             */
            min_cf_score?: number | null;
            /**
             * Format: int32
             * @description 480, 576, 720, 1080 or 2160.
             */
            min_resolution?: number | null;
            /**
             * @description Violation iff the file is a CAM, telesync, telecine, workprint or screener (DVDSCR)
             *     release, from the *arr's quality source and name. Absent on targets saved before the
             *     setting existed, which keep `false`; a new target created without it gets `true`.
             */
            reject_low_sources?: boolean | null;
            /** @description Violation iff the *arr reports `qualityCutoffNotMet`. */
            use_arr_cutoff?: boolean;
        };
        QualityTrace: {
            /**
             * Format: int64
             * @description The file's custom-format score, when the *arr reported one.
             */
            cf_score?: number | null;
            cutoff_not_met: boolean;
            /**
             * Format: int64
             * @description The profile's cutoff format score, when the target asks to meet it.
             */
            cutoff_score?: number | null;
            /** @description The file is a camera, telesync, telecine, workprint or screener source. */
            low_source?: boolean;
            /** Format: int64 */
            min_cf_score?: number | null;
            /** Format: int32 */
            min_resolution?: number | null;
            /** Format: int32 */
            resolution: number;
            result: components["schemas"]["Tri"];
            use_arr_cutoff: boolean;
        };
        QueueClientIn: {
            /**
             * Format: int64
             * @description A saved download client's id; `null` unlinks.
             */
            client_id?: number | null;
        };
        QueueClientOut: {
            /**
             * Format: int64
             * @description The linked saved download client; `null` when none is.
             */
            client_id?: number | null;
            client_name?: string | null;
            /** @description Why the last read failed: `unreachable`, `timeout`, `auth_failed`, `protocol`… */
            error?: string | null;
            /** Format: int64 */
            free_bytes?: number | null;
            /** @description `paused` or `disk_full` when the client holds downloads back as a whole. */
            held?: string | null;
            /**
             * Format: int64
             * @description Downloads in its queue.
             */
            items?: number | null;
            /** Format: int64 */
            left_bytes?: number | null;
            paused?: boolean | null;
            /**
             * Format: int64
             * @description When the queue was read (Unix seconds).
             */
            read_at?: number | null;
            /** Format: int64 */
            speed_bps?: number | null;
            /**
             * Format: int64
             * @description A saved client at the address of one of the *arr's own download clients (same host and
             *     port), to link with one click; `null` when none matches or the *arr could not be read.
             */
            suggested_client_id?: number | null;
        };
        /**
         * @description What queue automation does (docs/specs/queue-automation.md).
         * @enum {string}
         */
        QueueMode: "off" | "propose" | "auto";
        /** @description A provider's data quota. */
        QuotaIn: {
            /**
             * Format: int64
             * @description Length of the period in days, 1 to 366.
             */
            days: number;
            /**
             * Format: int64
             * @description Gigabytes per period, 0 to 1 000 000; 0 removes the quota.
             */
            gb: number;
            /**
             * Format: int64
             * @description How many days of posts the provider keeps (0 to 20 000; 0 = not stated). Only used for an age
             *     hint in the NZB library. Absent: leave it as it is.
             */
            retention_days?: number | null;
        };
        /** @description A provider's data quota (docs/specs/streaming.md §37). */
        QuotaStatus: {
            /** Format: int64 */
            limit_bytes: number;
            /**
             * Format: int64
             * @description Length of a period, seconds.
             */
            period_s: number;
            /** @description `open`, `near` (stops being a primary) or `spent` (not asked until the period ends). */
            standing: string;
            /**
             * Format: int64
             * @description When the current period began, Unix seconds.
             */
            started: number;
            /** Format: int64 */
            used_bytes: number;
        };
        RadarrDest: {
            /** Format: int64 */
            instance_id: number;
            minimum_availability?: components["schemas"]["MinimumAvailability"];
            /** Format: int64 */
            quality_profile_id: number;
            root_folder: string;
            /** @description Search for the movie right after adding. */
            search_on_add?: boolean;
            /** @description Radarr tag labels (`^[a-z0-9-]{1,32}$`); missing ones are created on first add. */
            tags?: string[];
        };
        /** @description One rating of a title. */
        RatingInfo: {
            /** @description `imdb`, `tmdb`, `metacritic`, `rottenTomatoes`, `trakt`, or `sonarr`. */
            source: string;
            /**
             * Format: double
             * @description 0–10 (IMDb, TMDb, Trakt, Sonarr) or 0–100 (Metacritic, Rotten Tomatoes).
             */
            value: number;
            /** Format: int64 */
            votes?: number | null;
        };
        Ready: {
            status: string;
        };
        /**
         * @description How one kind of queue action is decided (docs/specs/queue-automation.md §2).
         * @enum {string}
         */
        ReasonMode: "inherit" | "propose" | "auto";
        RecoveryCodes: {
            /** @description Shown this once. */
            recovery_codes: string[];
        };
        RefreshIn: {
            /** @description `imdb` or `wikidata`. */
            source: string;
        };
        RejectionCount: {
            /** Format: int64 */
            count: number;
            reason: string;
        };
        /** @description One release, as shown to the user. */
        ReleaseBrief: {
            /** Format: int64 */
            custom_format_score: number;
            /** @description What it would improve: `fills_missing`, `audio_language`, `subtitles`, `quality`. */
            improves: string[];
            indexer?: string | null;
            languages: string[];
            quality: string;
            /** @description The *arr would not grab it. */
            rejected: boolean;
            rejections: string[];
            /** Format: int64 */
            size: number;
            title: string;
        };
        /** @description The result of a release check (SPEC §6.4). */
        ReleaseCheckOut: {
            best?: components["schemas"]["ReleaseBrief"] | null;
            /**
             * Format: int64
             * @description Of those, how many would fix the item.
             */
            better: number;
            /** Format: int64 */
            checked_at: number;
            /** @description Whether the hunt still goes by it: recent enough, and the file has not changed since. */
            current: boolean;
            /**
             * Format: int64
             * @description Of those, how many the *arr would grab.
             */
            grabbable: number;
            /** @description Why the *arr rejects the releases that would fix it, most common first. */
            rejections: components["schemas"]["RejectionCount"][];
            /**
             * Format: int64
             * @description Releases the *arr found.
             */
            total: number;
            /**
             * Format: int64
             * @description Releases whose names do not say whether they fix it.
             */
            unverifiable: number;
            verdict: components["schemas"]["CheckVerdict"];
        };
        ReleaseCheckState: {
            /** @description Error code of the last check, if it failed. */
            error?: string | null;
            last?: components["schemas"]["ReleaseCheckOut"] | null;
            /** @description The check waits for others of its batch to finish. */
            queued: boolean;
            /** @description A check of this item is running; it can take a minute. */
            running: boolean;
            /**
             * Format: int64
             * @description Until when the best release of the last check can be taken; `None` when it cannot.
             */
            takeable_until?: number | null;
        };
        /** @description One picture of a release. */
        ReleaseImage: {
            /**
             * Format: int64
             * @description What it takes in the cache.
             */
            bytes: number;
            /** Format: int64 */
            id: number;
            /** @description Path of `/api/v1/search/images/{id}`. */
            url: string;
        };
        /** @description Where the pictures of a release stand. */
        ReleaseImages: {
            /**
             * Format: int32
             * @description With `loading`: files of the NZB looked at, of `total`.
             */
            done?: number | null;
            /**
             * @description With `failed`: `link_expired`, `not_usenet`, `grab_limit`, `nzb_unreachable`, `bad_nzb`,
             *     `no_provider`, `providers_unavailable` or `internal`; when the archives were all a release had and
             *     they did not open: `needs_password`, `wrong_password`, `archive_unsupported`, `incomplete` or
             *     `too_slow`.
             */
            error?: string | null;
            /** @description With `done`: the pictures in the NZB's order; none when it holds no picture. */
            images: components["schemas"]["ReleaseImage"][];
            /**
             * @description The release's key, for `/search/images/state`; empty when the release could not be named
             *     (an expired link).
             */
            key: string;
            /** @description `none` (never asked for), `queued`, `loading`, `done` or `failed`. */
            state: string;
            /** Format: int32 */
            total?: number | null;
        };
        /** @description One release an indexer brought, and what predatarr did with it. */
        ReleaseOut: {
            /**
             * @description `sent`, or why not: `filtered` (the release filter), `min_seeders` (below the link's
             *     minimum), `no_link` (no download link could be made).
             */
            decision: string;
            /** Format: int64 */
            indexer_id: number;
            indexer_name?: string | null;
            /**
             * @description On a sent release: `would_filter` (the filter only logs), `kept_guard` (the RSS guard kept
             *     it), `unsure` (a rule could not be decided), `filter_failed` (the filter could not judge).
             */
            note?: string | null;
            /**
             * Format: int64
             * @description The quality profile the rule was judged with.
             */
            profile_id?: number | null;
            profile_name?: string | null;
            /**
             * @description The filter rule behind `filtered` or a note: `quality_not_allowed`, `below_min_format_score`,
             *     `not_an_upgrade`, `size_limit`, `release_profile`.
             */
            rule?: string | null;
            /** Format: int64 */
            seeders?: number | null;
            /** @description The title the *arr got, when predatarr renamed it (language titles). */
            sent_title?: string | null;
            /** Format: int64 */
            size: number;
            /** @description The title as the indexer named it. */
            title: string;
            /** @description The title fits several library items, so it was left alone. */
            title_ambiguous: boolean;
            /** @description The title predatarr would give it, when the instance only logs renames. */
            would_title?: string | null;
        };
        /** @description A release profile that is for the release's item and indexer. */
        ReleaseProfileAnswer: {
            has_required?: components["schemas"]["Tri"] | null;
            /** Format: int64 */
            id: number;
            /** @description The ignored words the title holds. */
            ignored: string[];
            name: string;
            /** @description `pass`: it refuses the release for sure. */
            refuses: components["schemas"]["Tri"];
            /** @description The words of which the title must hold one. */
            required: string[];
        };
        ReleaseTaken: {
            /** Format: int64 */
            hunt_id: number;
            /** Format: int64 */
            item_id: number;
        };
        /**
         * @description The view of `POST /search/{id}/releases` (docs/specs/indexer-proxy.md §8.7). Lists are comma
         *     separated. A body, not a query string: the words of a manual search would land in the access
         *     log of any proxy in front (the same reason the NZB library filters in the browser).
         */
        ReleasesQuery: {
            audio?: string | null;
            category?: string | null;
            codec?: string | null;
            /** @description `asc` or `desc`. */
            dir?: string | null;
            /** @description `true`: only freeleech releases (download factor 0 or tagged `freeleech`). */
            freeleech?: boolean | null;
            group?: string | null;
            hdr?: string | null;
            /** @description Indexer ids. */
            indexer?: string | null;
            language?: string | null;
            /** @description 1–500, default 50. */
            limit?: number | null;
            /**
             * Format: int32
             * @description Days.
             */
            max_age?: number | null;
            /**
             * Format: double
             * @description At most this share of the download counts (0–10; 0.5 = half); a release that does not say does not pass.
             */
            max_download_factor?: number | null;
            /** Format: int64 */
            max_size?: number | null;
            /**
             * @description `true`: one row per release, its copies on other indexers listed with it (`copies`);
             *     `matched` then counts releases. Facets still count every copy.
             */
            merge?: boolean | null;
            /** Format: int64 */
            min_grabs?: number | null;
            /** Format: int64 */
            min_seeders?: number | null;
            /** Format: int64 */
            min_size?: number | null;
            offset?: number | null;
            /** @description `any` (default), `no` or `yes`. */
            password?: string | null;
            /** @description `true`: only releases with a Play button (Usenet with a download link). */
            playable?: boolean | null;
            protocol?: string | null;
            /** @description Words that must all be in the title; `"phrases"` and `-word` work. */
            q?: string | null;
            resolution?: string | null;
            /**
             * @description `published` (default), `title`, `indexer`, `protocol`, `size`, `grabs`, `seeders`, `peers`,
             *     `files`, `resolution`, `source`, `codec`, `audio`, `group`, `year` or `category`.
             */
            sort?: string | null;
            source?: string | null;
            /** @description The indexer's tags, any of them. */
            tag?: string | null;
        };
        /** @description One removal, for the report (spec §7). `would`: counted in `log` mode, not removed. */
        Removal: {
            /** Format: int64 */
            at: number;
            /** Format: int64 */
            indexer_id: number;
            /** Format: int64 */
            profile_id: number;
            rule: string;
            title: string;
            would: boolean;
        };
        RenameOut: {
            /** @description False for `log` mode: nothing was changed. */
            applied: boolean;
            /** Format: int64 */
            at: number;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            instance_id: number;
            /** Format: int64 */
            media_id?: number | null;
            original: string;
            renamed: string;
        };
        ReplaceIn: {
            /**
             * Format: int32
             * @description The row of the search to take.
             */
            row: number;
            search: string;
        };
        /** @description A release of the entry's film or episode that the search found. */
        ReplacementCandidate: {
            indexer: string;
            /**
             * Format: int64
             * @description Unix seconds, when the indexer said.
             */
            published?: number | null;
            /**
             * Format: int32
             * @description The row of the search.
             */
            row: number;
            /** Format: int64 */
            size: number;
            title: string;
        };
        ReplacementsIn: {
            /** @description The search started by `POST /nzb-library/{id}/replacement-search`. */
            search: string;
        };
        /**
         * @description The limits an indexer reports itself (spec §8.1): per day in its caps, and the last rate-limit
         *     headers of an answer.
         */
        ReportedOut: {
            /**
             * Format: int32
             * @description API hits per day (caps `apimax`).
             */
            api_max?: number | null;
            /**
             * Format: int32
             * @description Release downloads per day (caps `grabmax`).
             */
            grab_max?: number | null;
            /**
             * Format: int64
             * @description When that answer came (Unix seconds).
             */
            rate_at?: number | null;
            /**
             * Format: int64
             * @description `X-RateLimit-Limit`, `-Remaining` of the last answer, and when the window resets (Unix seconds).
             */
            rate_limit?: number | null;
            /** Format: int64 */
            rate_remaining?: number | null;
            /** Format: int64 */
            rate_reset_at?: number | null;
        };
        /** @description One request predatarr answered on its Torznab endpoint, or one RSS prefetch it made. */
        RequestOut: {
            /**
             * Format: int64
             * @description The *arr request this answer was part of, while what it got is kept
             *     (`GET /indexers/requests/arr/{id}`).
             */
            arr_request_id?: number | null;
            /**
             * Format: int64
             * @description Unix seconds.
             */
            at: number;
            /** @description The client key that asked, for source `client`. */
            client?: string | null;
            /**
             * @description Why, when `origin` is `error`: `indexer_unreachable`, `indexer_rate_limited` (the indexer
             *     refused, or is waited for after it did), `query_limit_reached` (the limit set here is spent, the
             *     indexer was not asked), `indexer_backing_off`, `grab_limit_reached`, …
             */
            error?: string | null;
            /** Format: int64 */
            extras: number;
            /**
             * Format: int64
             * @description Releases the release filter removed, and extra title searches made.
             */
            filtered: number;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            indexer_id: number;
            indexer_name: string;
            /**
             * Format: int64
             * @description The *arr that asked; `null` for a prefetch.
             */
            instance_id?: number | null;
            instance_name?: string | null;
            /** @description `caps`, `rss`, `search` or `grab`. */
            kind: string;
            /**
             * Format: int64
             * @description predatarr's time from the request arriving to the answer leaving.
             */
            ms: number;
            /**
             * @description `hit` (the cache, or for a grab the copy of the last few minutes), `miss` (the indexer),
             *     `coalesced`, `stale` or `error`.
             */
            origin: string;
            /**
             * @description The validated request as predatarr understood it (`t=movie&cat=2000&imdbid=…`), never with
             *     a key; `null` for a grab and for a manual search, which stays anonymous.
             */
            query?: string | null;
            /** Format: int64 */
            releases: number;
            /** @description `arr`, `prefetch`, `manual` or `client`. */
            source: string;
            /** @description A grab's release title, as the *arr saw it; `null` for a manual search or download. */
            title?: string | null;
        };
        RequestsOut: {
            /**
             * Format: int64
             * @description Pass as `before` for the next (older) page; `null` on the last page.
             */
            next_before?: number | null;
            /** @description Newest first. */
            requests: components["schemas"]["RequestOut"][];
        };
        ResetExhaustedResult: {
            /**
             * Format: int64
             * @description Exhausted and looping items given another chance.
             */
            affected: number;
        };
        RestoreReport: {
            audio_languages_restored: number;
            audio_languages_skipped: number;
            /**
             * @description Instances whose backup chose Bazarr for subtitles but that have no Bazarr connection here;
             *     they were restored with subtitle_fix = report. Connect Bazarr, then set it again.
             */
            bazarr_not_connected: string[];
            /** @description Client keys whose settings were restored. */
            clients_restored: string[];
            /** @description Client keys left as they are because an indexer they name is not here. */
            clients_skipped: string[];
            /** @description Rules in the file that were not applied. */
            discovery_rules_ignored: number;
            discovery_settings_restored: boolean;
            /** @description Download clients given their saved category and switch. */
            download_clients_restored: string[];
            /** @description Download clients not set up here: their address and key are not in the file. */
            download_clients_skipped: string[];
            dry_run: boolean;
            /**
             * @description Instances whose backup had index sync switched on while it is off here; it stays off until
             *     you switch it on. An instance whose sync is on here keeps its level and address.
             */
            indexer_sync_left_off: string[];
            /** @description Indexers created with the API key given in `secrets` (without a proxy: choose one after). */
            indexers_created: string[];
            /** @description Indexers whose settings and links were restored. */
            indexers_restored: string[];
            /** @description Backed-up indexers that don't exist here; add them (with their API key) and restore again. */
            indexers_skipped: string[];
            /** @description Instances created with the API key given in `secrets`. */
            instances_created: string[];
            instances_restored: string[];
            /** @description Backed-up instances that don't exist here; add them (with their API key) and restore again. */
            instances_skipped: string[];
            /** @description Links to instances that don't exist here. */
            links_skipped: number;
            /** @description Notification channels given their saved events and switch. */
            notify_channels_restored: string[];
            /**
             * @description Channels not set up here: their address is a secret the file does not hold. Add them in
             *     Settings.
             */
            notify_channels_skipped: string[];
            original_languages_restored: number;
            original_languages_skipped: number;
            /**
             * @description What the file has and this predatarr lacks: give its key or password in `secrets` and it is
             *     created.
             */
            secrets_needed: components["schemas"]["NeededSecret"][];
            /** @description Ignored series put back; those without episodes in the library here are counted as skipped. */
            series_ignores_restored: number;
            series_ignores_skipped: number;
            /** @description Which of `retention`, `snapshot_schedule` and `stream_settings` were replaced. */
            settings_restored: string[];
            targets_created: string[];
            targets_updated: string[];
            /** @description Title aliases and blocks put back. */
            title_aliases_restored: number;
            /** @description Those whose item is not in the library here (sync the instance, then restore again). */
            title_aliases_skipped: number;
            /** @description Usenet providers created with the password given in `secrets`. */
            usenet_providers_created: string[];
            /** @description Usenet providers given their saved settings; their server, user name and password stay. */
            usenet_providers_restored: string[];
        };
        /**
         * @description Days each kind of record is kept; `null` keeps it forever. The defaults are what predatarr
         *     kept before this was a setting.
         */
        Retention: {
            /**
             * Format: int64
             * @description What each *arr request got (1–90 days; at most 3,000 requests).
             * @default 7
             */
            arr_request_days: number | null;
            /**
             * Format: int64
             * @description Audit log (30–3650 days).
             * @default null
             */
            audit_days: number | null;
            /**
             * Format: int64
             * @description Daily release filter counts (30–3650 days).
             * @default 365
             */
            filter_stats_days: number | null;
            /**
             * Format: int64
             * @description Daily finding counts of the History page (30–3650 days).
             * @default 730
             */
            history_days: number | null;
            /**
             * Format: int64
             * @description Finished hunts (30–3650 days). Running ones are always kept.
             * @default null
             */
            hunt_days: number | null;
            /**
             * Format: int64
             * @description Daily indexer usage and call statistics (30–3650 days).
             * @default 365
             */
            indexer_stats_days: number | null;
            /**
             * Format: int64
             * @description Warnings and errors kept across restarts (1–365 days; at most 20,000 entries).
             * @default 14
             */
            log_days: number | null;
            /**
             * Format: int64
             * @description Closed outcomes and finished grabs (30–3650 days).
             * @default 730
             */
            outcome_days: number | null;
            /**
             * Format: int64
             * @description Finished download actions (7–3650 days). Open ones are always kept.
             * @default null
             */
            queue_action_days: number | null;
            /**
             * Format: int64
             * @description Indexer request log (1–365 days; at most 100,000 requests).
             * @default 30
             */
            request_log_days: number | null;
        };
        RetentionOut: {
            /**
             * Format: int64
             * @description Records deleted at once because the new settings no longer keep them.
             */
            removed: number;
            settings: components["schemas"]["Retention"];
        };
        RevokedSessions: {
            /** Format: int64 */
            revoked: number;
        };
        /**
         * @description What a signed-in person may do (SPEC §8.1.2).
         * @enum {string}
         */
        Role: "admin" | "viewer";
        RowCheck: {
            /** Format: int64 */
            checked_at: number;
            /** @description About the item's current file and newer than the last change of the *arr's setup. */
            current: boolean;
            verdict: string;
        };
        /**
         * @description A stored rule's definition (everything but id and position). It points at
         *     exactly one destination: `sonarr` for shows, or `radarr` for movies.
         */
        RuleDef: {
            action?: components["schemas"]["Action"];
            catalog?: components["schemas"]["Catalog"];
            enabled?: boolean;
            match?: components["schemas"]["Match"];
            name: string;
            radarr?: components["schemas"]["RadarrDest"] | null;
            sonarr?: components["schemas"]["SonarrDest"] | null;
        };
        RuleIn: {
            definition: components["schemas"]["RuleDef"];
            /**
             * Format: int64
             * @description 0 – 1000.
             */
            position?: number;
        };
        RuleOut: {
            definition: components["schemas"]["RuleDef"];
            /** Format: int64 */
            id: number;
            /**
             * Format: int64
             * @description Rules are checked in ascending position; the first match owns a show.
             */
            position: number;
            /** Format: int64 */
            updated_at: number;
        };
        RulePreview: {
            candidates: number;
            counts: components["schemas"]["DiscoveryCount"][];
            /** @description False if the destination's library hasn't been loaded yet (sequel checks assume "not in library"). */
            library_known: boolean;
            samples: components["schemas"]["DiscoveryPreviewSample"][];
        };
        RulePreviewIn: {
            definition: components["schemas"]["RuleDef"];
        };
        /** @description One run of the server, from its start to its end. */
        Run: {
            /** @description The commit the image was built from (12 characters), when the build said. */
            commit?: string | null;
            /** @description A panic's message and where it happened, or the error a run gave up with; credentials replaced. */
            detail?: string | null;
            /**
             * Format: int64
             * @description `null` while it runs. A `lost` run has its `last_seen_at` here: it ended within a minute of it.
             */
            ended_at?: number | null;
            ending?: components["schemas"]["RunEnding"] | null;
            /**
             * Format: int64
             * @description When it last said it was alive (once a minute).
             */
            last_seen_at: number;
            /** Format: int64 */
            started_at: number;
            version: string;
        };
        /**
         * @description How a run ended.
         * @enum {string}
         */
        RunEnding: "stopped" | "failed" | "panic" | "lost";
        /** @description What one run did (stored with the run, shown on the dashboard). */
        RunReport: {
            added: number;
            auto_approved: number;
            /** Format: int64 */
            duration_ms: number;
            /** @description Error codes met during the run. */
            errors: string[];
            failed: number;
            fetched: number;
            mapped: number;
            matched: number;
            /** @description `ok`, `partial`, `truncated` or `failed`. */
            outcome: string;
            /** Format: int32 */
            pages: number;
            proposed: number;
            season_monitored: number;
            skipped: number;
            /** @description `anilist`, or none (re-evaluation only). */
            source?: string | null;
            unmapped: number;
            /** @description Approved writes left waiting for the daily cap. */
            waiting_for_cap: number;
        };
        RunState: {
            /** Format: int64 */
            done: number;
            /**
             * Format: int64
             * @description When the next hunt cycle runs (Unix seconds).
             */
            next_cycle_at?: number | null;
            /**
             * Format: int64
             * @description When the next full sync is due (Unix seconds).
             */
            next_sync_at?: number | null;
            phase?: string | null;
            /** @description Commands planned for this cycle but not yet sent. */
            planned: number;
            running: boolean;
            syncing: boolean;
            /** Format: int64 */
            total: number;
        };
        SaveView: {
            dashboard?: boolean;
            /** @description 1–40 characters, one view per name. */
            name: string;
            /** @description At most 1000 characters of a query string: letters, digits and `-._~%+=&,:`. */
            query: string;
            sidebar?: boolean;
        };
        SavedSubtitles: {
            subtitles: components["schemas"]["SubtitleFile"][];
        };
        SavedView: {
            /** @description Shown with its count on the dashboard. */
            dashboard: boolean;
            /** Format: int64 */
            id: number;
            name: string;
            /** @description The Findings page's query string, without its `?`. */
            query: string;
            /** @description Listed in the sidebar. */
            sidebar: boolean;
        };
        /** @description When snapshots are written and how many are kept. */
        Schedule: {
            /**
             * @description When, in local time: five cron fields (minute hour day-of-month month day-of-week) or
             *     `@daily`, `@weekly`, `@monthly`, `@yearly`, `@hourly`. At most once an hour.
             * @default 17 3 * * *
             */
            cron: string;
            /**
             * @description Write snapshots on the schedule.
             * @default true
             */
            enabled: boolean;
            /**
             * Format: int64
             * @description Keep at most this many snapshots (1–1000); `null` sets no count.
             * @default 7
             */
            keep_count: number | null;
            /**
             * Format: int64
             * @description Delete snapshots older than this many days (1–3650); `null` sets no age. The newest
             *     snapshot is always kept.
             * @default null
             */
            keep_days: number | null;
            /**
             * @description The time zone `cron` is in, as an IANA name (`Europe/Berlin`); it follows daylight saving
             *     time. Empty: `utc_offset` counts instead.
             * @default
             */
            time_zone: string;
            /**
             * Format: int32
             * @description Local time as minutes from UTC (-720 – 840), e.g. 120 for UTC+02:00, used without a
             *     `time_zone`. A fixed offset: it does not follow daylight saving time.
             * @default 0
             */
            utc_offset: number;
        };
        /** @enum {string} */
        Scheme: "http" | "https" | "socks5" | "socks5h" | "wireguard" | "openvpn";
        /** @enum {string} */
        Sdh: "include" | "exclude";
        /** @description Another indexer's copy of a merged release. */
        SearchCopy: {
            /** @description Like `SearchRelease::download`. */
            download?: string | null;
            /**
             * Format: int32
             * @description The row's number within the search.
             */
            id: number;
            indexer: string;
            /** Format: int64 */
            indexer_id: number;
        };
        /** @description The facets, each counted over the releases that pass every filter except its own. */
        SearchFacets: {
            audios: components["schemas"]["FacetValue"][];
            categories: components["schemas"]["FacetValue"][];
            codecs: components["schemas"]["FacetValue"][];
            /** @description The 30 most common groups. */
            groups: components["schemas"]["FacetValue"][];
            hdrs: components["schemas"]["FacetValue"][];
            indexers: components["schemas"]["FacetValue"][];
            languages: components["schemas"]["FacetValue"][];
            protocols: components["schemas"]["FacetValue"][];
            resolutions: components["schemas"]["FacetValue"][];
            sources: components["schemas"]["FacetValue"][];
            /** @description The 30 most common tags of the indexers. */
            tags: components["schemas"]["FacetValue"][];
        };
        SearchIn: {
            /**
             * @description Search only the answers the indexers gave before and predatarr still caches (searches and RSS
             *     polls), matched by predatarr: no indexer is asked, nothing counts against a limit and nothing
             *     lands in the request log.
             */
            cache_only?: boolean;
            /** @description Newznab category ids (at most 32); empty = every category. */
            categories?: number[];
            /**
             * Format: int32
             * @description TV search only, with a season: 0–9999.
             */
            ep?: number | null;
            /** @description Search by IMDb id (`tt` and 7–10 digits, or the digits). Movie or TV searches only. */
            imdb_id?: string | null;
            /** @description The indexers to ask (at most 200); empty = every enabled indexer. */
            indexers?: number[];
            kind?: components["schemas"]["SearchKind"];
            /**
             * @description The text to search for, 0–256 characters. It may hold ids as `{ImdbId:tt0133093}`,
             *     `{TvdbId:81189}` or `{TmdbId:603}`. Empty text with no id lists the newest releases of each
             *     indexer (one page each).
             */
            q?: string;
            /**
             * Format: int32
             * @description TV search only: 0–9999.
             */
            season?: number | null;
            /**
             * Format: int64
             * @description Search by TMDB id (digits, up to 12). Movie or TV searches only.
             */
            tmdb_id?: number | null;
            /**
             * Format: int64
             * @description Search by TVDB id (digits, up to 12). TV searches only.
             */
            tvdb_id?: number | null;
        };
        /** @enum {string} */
        SearchKind: "search" | "movie" | "tv";
        /** @description One page of a search's releases. */
        SearchPage: {
            facets: components["schemas"]["SearchFacets"];
            limit: number;
            /** @description The ones that pass the filters. */
            matched: number;
            offset: number;
            releases: components["schemas"]["SearchRelease"][];
            /** @description Every release of the search. */
            total: number;
        };
        /** @description One release of a search. */
        SearchRelease: {
            categories: number[];
            /** @description `movies`, `tv`, `audio`, `pc`, `console`, `xxx`, `books` or `other`, from the main category. */
            category?: string | null;
            /**
             * @description With `merge`: the same release on other indexers (same title words, protocol and size),
             *     in the order they were found. Empty otherwise.
             */
            copies: components["schemas"]["SearchCopy"][];
            /**
             * @description Path of `/api/v1/search/download/{indexer}/{token}` for the release file, valid 24 h;
             *     `null` when no link could be made.
             */
            download?: string | null;
            /**
             * Format: double
             * @description How much of the download counts toward the ratio (0 = free, 0.5 = half) and the upload credit
             *     (2 = double), when the indexer says.
             */
            download_factor?: number | null;
            /**
             * Format: int64
             * @description How many files the release has, when the indexer says.
             */
            files?: number | null;
            /** @description The download costs nothing (download factor 0, or the indexer tags it `freeleech`). */
            freeleech: boolean;
            /**
             * Format: int64
             * @description How often the release was downloaded, when the indexer says.
             */
            grabs?: number | null;
            /**
             * Format: int32
             * @description The row's number within the search.
             */
            id: number;
            images?: components["schemas"]["ReleaseImages"] | null;
            indexer: string;
            /** Format: int64 */
            indexer_id: number;
            /** @description The indexer's page for the release (http or https). */
            info_url?: string | null;
            /** @description `magnet:?…` when the indexer gives one. */
            magnet_url?: string | null;
            /**
             * Format: double
             * @description The ratio and the seed time in seconds the tracker asks for, when it says.
             */
            min_ratio?: number | null;
            /** Format: int64 */
            min_seed_time?: number | null;
            /** @description What the title says. */
            parsed: components["schemas"]["ParsedRelease"];
            /** @description The indexer flags the release as password protected. */
            passworded?: boolean | null;
            /** Format: int64 */
            peers?: number | null;
            /** @description `usenet` or `torrent`. */
            protocol: string;
            /**
             * Format: int64
             * @description Unix seconds; `null` when the indexer gave no usable date.
             */
            published?: number | null;
            /**
             * Format: int64
             * @description Torrents: seeders and peers (seeders included), when the indexer says.
             */
            seeders?: number | null;
            /** Format: int64 */
            size: number;
            /** @description The indexer's tags for the release, lower case, at most 8. */
            tags: string[];
            title: string;
            /** Format: double */
            upload_factor?: number | null;
            /**
             * @description This user marked the film or episode watched (any release of it, streaming.md §43); for a
             *     name that says neither, this release.
             */
            watched: boolean;
        };
        /** @description `202` answer of `POST /search`. */
        SearchStarted: {
            /** @description 32 hex digits. */
            id: string;
        };
        /**
         * @description Where a search stands.
         * @enum {string}
         */
        SearchState: "running" | "done" | "cancelled";
        SearchStatus: {
            /** @description Only the cached answers were searched; no indexer was asked. */
            cache_only: boolean;
            /** Format: int64 */
            finished?: number | null;
            id: string;
            /** @description In indexer name order. */
            indexers: components["schemas"]["IndexerProgress"][];
            /**
             * Format: int64
             * @description Unix seconds.
             */
            started: number;
            state: components["schemas"]["SearchState"];
            /** @description Releases collected so far, over all indexers. */
            total: number;
        };
        SeasonInfo: {
            /**
             * Format: int64
             * @description Monitored episodes that aired or have a file.
             */
            episode_count: number;
            /** Format: int64 */
            file_count: number;
            monitored: boolean;
            /** Format: int64 */
            number: number;
            /** Format: int64 */
            size_on_disk: number;
            /** Format: int64 */
            total_episode_count: number;
        };
        SendArr: {
            /** Format: int64 */
            id: number;
            kind: string;
            name: string;
        };
        SendClient: {
            /** Format: int64 */
            id: number;
            kind: string;
            name: string;
        };
        SendIn: {
            target: components["schemas"]["SendTarget"];
        };
        SendResult: {
            /** @description The *arr's verdict, for a push: it approved the release and grabbed it. */
            approved?: boolean | null;
            code?: string | null;
            /**
             * Format: int64
             * @description The library entry the NZB is kept in, when a push saved it there.
             */
            entry_id?: number | null;
            /** @description What happened, in words that are safe to show. */
            message: string;
            /** @description The client took the file, or the *arr answered (see `approved`). */
            ok: boolean;
            /** @description Why the *arr did not take it, in its own words. */
            rejections: string[];
        };
        SendSearchIn: {
            /**
             * Format: int64
             * @description The release's indexer and token, as in `POST /stream`.
             */
            indexer: number;
            target: components["schemas"]["SendTarget"];
            token: string;
        };
        SendTarget: {
            /** Format: int64 */
            id: number;
            /** @enum {string} */
            kind: "client";
        } | {
            /** Format: int64 */
            id: number;
            /** @enum {string} */
            kind: "arr";
            /** @description The address the *arr fetches the NZB from; omit for the one `GET /send-targets` names. */
            origin?: string | null;
        };
        SendTargets: {
            /** @description Instances the push is switched on for. */
            arrs: components["schemas"]["SendArr"][];
            /** @description Enabled download clients. */
            clients: components["schemas"]["SendClient"][];
            /**
             * @description The address the *arr is told to fetch the NZB from, as worked out for this page: the configured
             *     public origin, else the address the page was opened at.
             */
            origin?: string | null;
        };
        SendTestResult: {
            code?: string | null;
            /** @description What happened, in words that are safe to show. */
            message: string;
            ok: boolean;
        };
        /** @enum {string} */
        SequelMode: "library_only" | "filter" | "skip";
        SeriesIgnoreIn: {
            /** @description At most 200 characters. */
            reason?: string | null;
            /**
             * Format: int64
             * @description Unix seconds to ignore until; omit for "forever".
             */
            until?: number | null;
        };
        SeriesIgnoreOut: {
            /** Format: int64 */
            created_at: number;
            /**
             * Format: int64
             * @description Episodes it covers now; later ones are added as the sync finds them.
             */
            episodes: number;
            /** Format: int64 */
            instance_id: number;
            instance_name?: string | null;
            reason?: string | null;
            /**
             * Format: int64
             * @description The Sonarr series id.
             */
            series_arr_id: number;
            title?: string | null;
            /**
             * Format: int64
             * @description Unix seconds the ignore ends; `null` for no end.
             */
            until?: number | null;
        };
        /**
         * @description What Sonarr calls a series' type; the target an episode gets may depend on it.
         * @enum {string}
         */
        SeriesType: "standard" | "daily" | "anime";
        /** @description Where a server is and how it is let in. Sealed in the database, write-only in the API. */
        ServerConfig: {
            /** @description An API key (Jellyfin and Emby: Dashboard → API keys) or a Plex token. */
            token: string;
            /** @description `https://jellyfin.lan:8920`, or `http://…` where the server allows it. No path, no login. */
            url: string;
        };
        /** @enum {string} */
        ServerKind: "jellyfin" | "emby" | "plex";
        SessionInfo: {
            /** Format: int64 */
            created_at: number;
            /** @description True for the session making this request. */
            current: boolean;
            /** @description A short device name such as "Firefox on Linux"; the User-Agent itself is not kept. */
            device?: string | null;
            /** Format: int64 */
            expires_at: number;
            /** Format: int64 */
            id: number;
            /** @description The client address the session was opened from, as the proxy rules trust it. */
            ip?: string | null;
            /** Format: int64 */
            last_seen_at: number;
            username: string;
        };
        SetLogLevel: {
            /**
             * @description The same text as `PREDATARR_LOG`: `debug`, or `info,predatarr::usenet=debug`. At most 256
             *     characters. `null` returns to the default.
             */
            filter?: string | null;
        };
        SetupChange: {
            /**
             * Format: int64
             * @description Unix seconds of the sync that saw the change.
             */
            at: number;
            /**
             * Format: int64
             * @description Items the re-arm covers: exhausted and looping ones. Counted while `pending`.
             */
            given_up: number;
            /** @description Given-up items (exhausted or looping) are waiting for a person to re-arm them. */
            pending: boolean;
        };
        /** @description The sizes the *arr takes for the release's quality and length. */
        SizeAnswer: {
            /**
             * Format: int64
             * @description Bytes; a larger release is surely refused.
             */
            max?: number | null;
            /**
             * Format: int64
             * @description Bytes; a smaller release is surely refused.
             */
            min?: number | null;
            /** Format: int32 */
            minutes_high: number;
            /**
             * Format: int32
             * @description The minutes counted. They differ when it is not sure which episodes the release is for.
             */
            minutes_low: number;
        };
        /** @description An indexer behind a combined entry that was not asked. */
        SkippedOut: {
            /** Format: int64 */
            indexer_id: number;
            /** @description `null` once the indexer is deleted. */
            indexer_name?: string | null;
            /**
             * @description `rss_off` (the link's RSS is off), `search_off` (its searches are off), `categories` (the
             *     link has none of the categories asked for), `unsupported` (the indexer offers no such search),
             *     `no_title` (it cannot search by the ids sent and the item is not in the library).
             */
            reason: string;
        };
        /**
         * @description How the mail server is reached. There is no plain-text choice.
         * @enum {string}
         */
        SmtpSecurity: "tls" | "starttls";
        SnapshotOut: {
            /** Format: int64 */
            bytes: number;
            name: string;
        };
        SnapshotSchedule: {
            /** @description Where the snapshots are written, inside the container. */
            dir: string;
            /** Format: int64 */
            last_bytes?: number | null;
            /**
             * @description Why the last one failed: `disk_full` or `failed` (details are in the log). `null` when it
             *     worked.
             */
            last_error?: string | null;
            /**
             * Format: int64
             * @description When the last stored snapshot that worked finished.
             */
            last_ok_at?: number | null;
            /**
             * Format: int64
             * @description When the last stored snapshot was started, by the schedule or by hand.
             */
            last_run_at?: number | null;
            /**
             * Format: int64
             * @description When the next scheduled snapshot is written (Unix seconds); a time already past means at
             *     once. `null` while the schedule is off.
             */
            next_run_at?: number | null;
            /** @description A snapshot is being written now. */
            running: boolean;
            settings: components["schemas"]["Schedule"];
            /** @description The snapshots in the directory, newest first. */
            snapshots: components["schemas"]["Stored"][];
        };
        SonarrDest: {
            /** Format: int64 */
            instance_id: number;
            monitor?: components["schemas"]["Monitor"];
            /** Format: int64 */
            quality_profile_id: number;
            root_folder: string;
            /** @description Search for already-aired episodes right after adding. */
            search_on_add?: boolean;
            season_folder?: boolean;
            /** @description Sonarr tag labels (`^[a-z0-9-]{1,32}$`); missing ones are created on first add. */
            tags?: string[];
        };
        /** @description Root folders, quality profiles and tags of a Sonarr or Radarr instance. */
        SonarrOptions: {
            quality_profiles: components["schemas"]["IdName"][];
            root_folders: string[];
            tags: components["schemas"]["IdName"][];
        };
        /**
         * @description Where a candidate came from.
         * @enum {string}
         */
        Source: "anilist" | "tvmaze" | "wikidata";
        SourceHealth: {
            /** @description Stable error code (no bodies, no URLs). */
            last_error?: string | null;
            /** Format: int64 */
            last_error_at?: number | null;
            /** Format: int64 */
            last_ok_at?: number | null;
        };
        SourceOut: {
            /** @description A stable code, never a URL or a response body. */
            last_error?: string | null;
            /** Format: int64 */
            last_ok_at?: number | null;
            /** Format: int64 */
            last_pass_at?: number | null;
            /** Format: int64 */
            rows_kept: number;
            running: boolean;
            /** @description `imdb` or `wikidata`. */
            source: string;
            /** @description `never`, `ok` or `error`. */
            status: string;
        };
        SourcesHealth: {
            anilist: components["schemas"]["SourceHealth"];
            /**
             * Format: int64
             * @description AniList has failed every attempt since then.
             */
            anilist_failing_since?: number | null;
            arm: components["schemas"]["SourceHealth"];
            fribb: components["schemas"]["SourceHealth"];
            kometa: components["schemas"]["SourceHealth"];
            tvmaze: components["schemas"]["SourceHealth"];
            wikidata: components["schemas"]["SourceHealth"];
        };
        SourcesOut: {
            /**
             * Format: int64
             * @description Items in the live index (instances that switched titles on).
             */
            indexed: number;
            /**
             * Format: int64
             * @description Items stored, and how many have an alternative title.
             */
            items: number;
            /** Format: int64 */
            resolved: number;
            sources: components["schemas"]["SourceOut"][];
        };
        /** @description Another indexer's copy of the release to start. */
        StartCopy: {
            /** Format: int64 */
            indexer: number;
            token: string;
        };
        StartIn: {
            /**
             * @description Other indexers' copies of the same release (`SearchRelease::copies`), tried in order when the
             *     first one's file cannot be fetched. At most 4.
             */
            alternates?: components["schemas"]["StartCopy"][];
            /**
             * Format: int64
             * @description The indexer the release came from (`/search`).
             */
            indexer: number;
            /** @description The release's token from the search result (the same one the download link carries). */
            token: string;
        };
        StartNzbIn: {
            /**
             * @description A name for the stream and for the library entry, 1 to 255 characters. Default: the first
             *     file's name in the NZB.
             */
            name?: string | null;
            /**
             * Format: int64
             * @description A saved proxy to fetch `url` through (Settings, Proxies).
             */
            proxy?: number | null;
            /** @description The NZB itself: an uploaded file's text, or pasted text. Up to 16 MiB. Give this or `url`. */
            text?: string | null;
            /**
             * @description An https address that serves an NZB. It must lead to a public address, and a redirect may only
             *     stay on its host, as for an indexer's release link.
             */
            url?: string | null;
        };
        StatDay: {
            /**
             * Format: int64
             * @description Releases a title matched but two library items share it.
             */
            ambiguous: number;
            /**
             * Format: int64
             * @description Days since 1970-01-01 (UTC).
             */
            day: number;
            /**
             * Format: int64
             * @description Searches that also ran text searches.
             */
            expanded: number;
            /** Format: int64 */
            extra_queries: number;
            /** Format: int64 */
            instance_id: number;
            /** Format: int64 */
            renamed: number;
            /**
             * Format: int64
             * @description Renames `log` mode only counted.
             */
            would_rename: number;
        };
        /** @enum {string} */
        State: "pending" | "filtered_out" | "unmapped" | "expired" | "skipped" | "proposed" | "approved" | "adding" | "added" | "season_monitored" | "rejected" | "failed";
        StatsDayOut: {
            /**
             * Format: int64
             * @description Response times of that day's (or hour's) successful searches.
             */
            avg_ms?: number | null;
            /** Format: int64 */
            cache_hits: number;
            /** @description The UTC day, `YYYY-MM-DD`; `YYYY-MM-DDTHH` for an hour. */
            date: string;
            /**
             * Format: int64
             * @description Searches (not grabs) that failed upstream.
             */
            failed: number;
            /** Format: int64 */
            grabs: number;
            /** Format: int64 */
            p95_ms?: number | null;
            /**
             * Format: int64
             * @description Queries that reached the indexer, and answers served from the cache instead.
             */
            queries: number;
            /** Format: int64 */
            stale_served: number;
        };
        StatsOut: {
            /**
             * Format: int64
             * @description Days covered; an hourly range is rounded up to whole days.
             */
            days: number;
            /** @description `day` or `hour`: the span of each entry of an indexer's `days`. */
            granularity: string;
            /**
             * Format: int64
             * @description The hours covered when asked for hours.
             */
            hours?: number | null;
            indexers: components["schemas"]["IndexerStatsOut"][];
            /**
             * Format: int64
             * @description Days of hourly rows the limit estimates look at.
             */
            limit_days: number;
        };
        /** @enum {string} */
        Status: "excluded" | "missing" | "violation" | "unknown" | "ok";
        Storage: {
            /**
             * Format: int64
             * @description The database file (its pages) and its write-ahead log.
             */
            database_bytes: number;
            disk?: components["schemas"]["Disk"] | null;
            parts: components["schemas"]["Part"][];
            /**
             * Format: int64
             * @description Pages of the file kept for reuse: no data, given back to the disk in steps.
             */
            reusable_bytes: number;
            /**
             * Format: int64
             * @description Everything predatarr keeps in the data directory: the database and every file part.
             */
            total_bytes: number;
            /** @description What happens when the whole volume runs out of room. */
            when_disk_full: string;
        };
        /** @description Files added up under one name. */
        StorageGroup: {
            /** Format: int64 */
            bytes: number;
            /**
             * Format: int64
             * @description Bytes per hour of video, over the files whose length is known.
             */
            bytes_per_hour?: number | null;
            /** Format: int64 */
            files: number;
            /**
             * Format: int64
             * @description The instance or target; `0` for "no target", absent for a quality.
             */
            id?: number | null;
            name: string;
        };
        StorageOut: {
            /** Format: int64 */
            bytes: number;
            /** Format: int64 */
            bytes_per_hour?: number | null;
            /** Format: int64 */
            files: number;
            /** @description Each list leaves its own filter out, so it always shows every choice; largest first. */
            instances: components["schemas"]["StorageGroup"][];
            next_offset?: number | null;
            qualities: components["schemas"]["StorageGroup"][];
            targets: components["schemas"]["StorageGroup"][];
            titles: components["schemas"]["StorageTitle"][];
            /** @description Titles that match, in all. */
            total: number;
        };
        StorageTitle: {
            /** Format: int64 */
            bytes: number;
            /** Format: int64 */
            bytes_per_hour?: number | null;
            /**
             * Format: int64
             * @description Bytes above that usual size, 0 when at or below it.
             */
            extra_bytes: number;
            /** Format: int64 */
            files: number;
            /**
             * Format: int64
             * @description The title's page in the library.
             */
            id: number;
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            /** @description `movie` or `series`. */
            media: string;
            /** @description The qualities of its files, the largest share first. */
            qualities: string[];
            /**
             * Format: double
             * @description How many times the usual size of files of the same kind, quality and length it is. Absent when
             *     the length is unknown or fewer than five such files exist.
             */
            times_usual?: number | null;
            title: string;
            /** Format: int64 */
            year?: number | null;
        };
        /** @description A stored snapshot. */
        Stored: {
            /** Format: int64 */
            bytes: number;
            /**
             * Format: int64
             * @description When it was written (Unix seconds), from its name.
             */
            created_at: number;
            /** @description The file name in the backups directory, e.g. `predatarr-20261029-031700Z.db`. */
            name: string;
        };
        StreamAudio: {
            /** Format: int32 */
            channels: number;
            codec: string;
            /** @description This track is that one, converted on the server for a browser that cannot decode it. */
            converted_from?: number | null;
            default: boolean;
            index: number;
            language: string;
            name: string;
            /**
             * Format: int32
             * @description Samples per second; 0 when the file does not say.
             */
            sample_rate: number;
        };
        /** @description A chapter of the video file, for the seek bar and the chapter menu (§39). */
        StreamChapter: {
            /** Format: int64 */
            end_ms: number;
            /** @description `intro`, `recap` or `credits` when the title says so (a button offers to skip it). */
            skip?: string | null;
            /** Format: int64 */
            start_ms: number;
            /** @description Plain text from the file, cleaned: control and direction characters removed, 120 characters. */
            title: string;
        };
        /** @description What the check of the articles found, also on a stream it stopped. */
        StreamChecked: {
            /** Format: double */
            mbps: number;
            missing: number;
            sampled: number;
            /** @description `ok`, `degraded` or `failed`. */
            verdict: string;
        };
        /** @description One file of a release as the page lists it. */
        StreamEntry: {
            encrypted: boolean;
            id: number;
            /** @description `video` (play it), `image` or `epub` (open it), `other` (listed only). */
            kind: string;
            /** @description The path inside the release, `/` between folders. */
            name: string;
            /** @description `file`, `split`, `rar`, `7z` or `zip`. */
            packing: string;
            /** @description Posted files it is made of (volumes of an archive, pieces of a split file). */
            parts: number;
            /** @description For a video: the key its position is saved under (`PUT /positions/{key}`); empty otherwise. */
            resume_key: string;
            /**
             * Format: int64
             * @description For a video: seconds to resume from, 0 if none.
             */
            resume_seconds: number;
            /** Format: int64 */
            size: number;
            /** @description `false` when the size is the encoded size of the file's articles, not the file's own. */
            size_exact: boolean;
            /** @description For a video: marked watched. */
            watched: boolean;
        };
        /** @description Why a session failed: a fixed code for programs and a text for people. */
        StreamFailure: {
            code: string;
            message: string;
        };
        /** @description What the media file is and how it is posted; known before it can play. */
        StreamFile: {
            /** @description Unpacked in sequence, so a seek reads its way there. */
            compressed: boolean;
            /** @description What its first bytes showed: `ebml`, `mp4`, `ts`, `avi` or `flv`. */
            container: string;
            encrypted: boolean;
            /** @description `file`, `split`, `rar`, `7z` or `zip`. */
            packing: string;
            /** @description The posted files it is read from (every RAR volume, every split piece). */
            posted_files: number;
            /** Format: int64 */
            size: number;
        };
        StreamFiles: {
            entries: components["schemas"]["StreamEntry"][];
            /** @description The release holds more files than are listed. */
            truncated: boolean;
        };
        /** @description What the pre-playback check found, for the player to show. */
        StreamHealth: {
            /**
             * Format: double
             * @description The film's average bitrate, megabytes per second.
             */
            bitrate_mbps: number;
            /**
             * Format: double
             * @description Measured download speed, megabytes per second.
             */
            mbps: number;
            missing: number;
            sampled: number;
            /** @description Measured speed is below what playback needs. */
            slow: boolean;
            /** @description `ok` or `degraded` (a failed check never reaches `ready`). */
            verdict: string;
        };
        StreamInfo: {
            /** @description The release was read, so its files can be listed (`GET /files`) and one of them played. */
            browsable: boolean;
            /** @description A download was cut because the provider could not deliver part of the file. */
            download_stopped: boolean;
            failure?: components["schemas"]["StreamFailure"] | null;
            /** @description The media file's name, once it is known. */
            file_name?: string | null;
            id: string;
            /**
             * Format: int64
             * @description The NZB Library entry holding this NZB, if it is saved.
             */
            library_id?: number | null;
            /** @description That entry has a poster. */
            library_poster: boolean;
            notice?: components["schemas"]["StreamFailure"] | null;
            phase: string;
            progress: components["schemas"]["StreamProgress"];
            ready?: components["schemas"]["StreamReady"] | null;
            /** @description The NZB arrived, so it can be saved to the NZB Library. */
            saveable: boolean;
            /** @description The release is encrypted and waits for a password (`POST /stream/{id}/password`). */
            unlockable: boolean;
        };
        /** @description What the NZB lists. */
        StreamNzb: {
            articles: number;
            /** Format: int64 */
            encoded_bytes: number;
            files: number;
        };
        /** @description A password for an encrypted release, typed by its owner. */
        StreamPassword: {
            /** @description Tried in place of what the indexer offered. Never logged, and kept only if the NZB is saved. */
            password: string;
        };
        /** @description How far a stream has come, on every answer (docs/specs/streaming.md §19). It names nothing. */
        StreamProgress: {
            /** @description Articles the server is fetching right now, for every stream together. */
            articles_in_flight: number;
            /**
             * Format: int64
             * @description Bytes taken from the media file so far.
             */
            bytes_read: number;
            checked?: components["schemas"]["StreamChecked"] | null;
            /** Format: int64 */
            elapsed_ms: number;
            file?: components["schemas"]["StreamFile"] | null;
            /**
             * Format: int64
             * @description How long the last segment took, queueing included; 0 before the first.
             */
            last_build_ms: number;
            nzb?: components["schemas"]["StreamNzb"] | null;
            /**
             * @description Where the articles come from: `all` are read from an offline copy on this server, `part` of
             *     them (the rest from Usenet) or `none`. Absent until the NZB is known. Looked at when the
             *     stream starts and again once it is ready.
             */
            on_disk?: string | null;
            providers: components["schemas"]["StreamProvider"][];
            /**
             * Format: int64
             * @description Milliseconds since anything moved.
             */
            quiet_ms: number;
            /** @description The start used what an earlier one learned, so the speed is the one measured then. */
            remembered: boolean;
            segments_building: number;
            /** Format: int64 */
            segments_built: number;
            /** Format: int64 */
            segments_failed: number;
            /** @description When each step began; the last one is running unless the stream failed. */
            timeline: components["schemas"]["StreamStep"][];
            work?: components["schemas"]["StreamWork"] | null;
        };
        /** @description A provider as the stream sees it. Its last error stays with the AI API. */
        StreamProvider: {
            /** @description `closed` (working), `open` (not asked for now) or `half_open` (trying again). */
            breaker: string;
            /** Format: int64 */
            dials_failed: number;
            /**
             * Format: int64
             * @description While a "try later" answer holds back new connections: milliseconds left.
             */
            hold_ms?: number | null;
            in_use: number;
            max_connections: number;
            name: string;
            /**
             * Format: int64
             * @description While open: milliseconds until it is tried again.
             */
            retry_in_ms?: number | null;
        };
        StreamReady: {
            audio: components["schemas"]["StreamAudio"][];
            chapters: components["schemas"]["StreamChapter"][];
            /**
             * @description This release's own digest, for what belongs to the release and not the film (subtitle
             *     timing, the picture shader); also the key places were kept under before §43.
             */
            copy_key: string;
            /** Format: int64 */
            duration_ms: number;
            /**
             * Format: double
             * @description Frames per second, when the file states it.
             */
            frame_rate?: number | null;
            /** Format: int64 */
            gap_bytes: number;
            health: components["schemas"]["StreamHealth"];
            /** Format: int32 */
            height: number;
            /**
             * @description Image subtitles (PGS, VobSub): pictures from `/pictures/{index}`, laid over the film by the
             *     player, since HLS carries text only.
             */
            image_subtitles: components["schemas"]["StreamSubtitle"][];
            /** Format: int64 */
            missing_articles: number;
            /**
             * @description A picture of any moment can be had from `/preview/<n>.m4s` while the pointer is on the seek
             *     bar (§44). False where one picture would cost far more than it is worth: a file unpacked in
             *     sequence, or video the server converts.
             */
            previews: boolean;
            release_name: string;
            /**
             * @description What the place and the watched mark are kept under (`PUT /positions/{key}`): one key per
             *     film or episode when the name says which (§43), so every release of it shares them; per
             *     release otherwise. A keyed digest: it says nothing about the release.
             */
            resume_key: string;
            segments: number;
            /**
             * Format: int64
             * @description Frames of converted sound so far that are silence because the server does not read their form (DTS,
             *     docs/specs/streaming.md §26.1). Grows as segments are made; the player page says so. Frames lost to damage
             *     are not in it.
             */
            silent_audio_frames: number;
            subtitles: components["schemas"]["StreamSubtitle"][];
            /** Format: int64 */
            unavailable_articles: number;
            video_codec: string;
            /**
             * @description The video is converted to H.264 on the server (docs/specs/streaming.md §17): it costs CPU and
             *     the first picture may take longer.
             */
            video_converted: boolean;
            video_range: string;
            /** Format: int32 */
            width: number;
        };
        /** @description One stream, running or ended. */
        StreamRow: {
            /** Format: int64 */
            bytes_read: number;
            /** Format: int64 */
            created_at: number;
            /**
             * Format: int64
             * @description When it ended; absent while it runs.
             */
            ended_at?: number | null;
            /** @description `stopped`, `idle`, `left`, `replaced`, `settings_changed`, `access_ended` or `retried`; absent while it runs. */
            ended_by?: string | null;
            /** @description The failure's stable code and the text the player showed. */
            failure_code?: string | null;
            failure_message?: string | null;
            /** @description `ok`, `degraded` or `failed`, once the release was checked. */
            health?: string | null;
            id: string;
            /** @description Started by whoever asks: only those open in the player, every other answers not found. */
            mine: boolean;
            /**
             * @description How much is read from an offline copy on this server instead of Usenet: `all`, `part` or
             *     `none`; absent until the NZB is known.
             */
            on_disk?: string | null;
            /** @description How the media is posted: `file`, `split`, `rar`, `7z` or `zip`. */
            packing?: string | null;
            /** @description `fetching_nzb`, `probing`, `checking`, `opening`, `ready`, `browse` or `failed`. */
            phase: string;
        };
        /** @description How streaming behaves (docs/specs/streaming.md §17.4). */
        StreamSettings: {
            /**
             * @description A cast link also works over plain http: for a TV on the local network that cannot trust
             *     predatarr's own certificate. The film then crosses the network unencrypted.
             */
            cast_http: boolean;
            /**
             * @description Play XviD/DivX (MPEG-4 part 2) video by converting it to H.264 on the server. It uses CPU: about
             *     one core per converted stream. Off: those files are refused by name.
             */
            convert_video: boolean;
            /**
             * Format: int64
             * @description Cap on what is downloaded from the Usenet providers, megabits per second; 0 = no cap.
             */
            download_limit_mbps: number;
            /**
             * @description Check a Usenet release's articles on these providers before Sonarr or Radarr get its NZB, and
             *     refuse a clearly incomplete one so they take the next release (indexer-proxy spec §5.8). Acts
             *     only while a provider is enabled.
             */
            grab_check: boolean;
            /**
             * Format: int64
             * @description Days between automatic availability checks of the NZB library (0 to 365); 0 = off.
             */
            library_check_days: number;
            /**
             * Format: int64
             * @description The saved proxy every Usenet connection takes, and a stream's NZB fetch when its indexer has
             *     no proxy of its own; `null` = direct.
             */
            proxy_id?: number | null;
            /**
             * Format: int64
             * @description Cap on what is sent to players and downloads, megabits per second; 0 = no cap.
             */
            serve_limit_mbps: number;
            /**
             * Format: int64
             * @description Seconds a stream lives after its page was closed or reloaded (5 to 300).
             */
            stream_detach_s: number;
            /**
             * Format: int64
             * @description Seconds without a request after which a stream ends (30 to 3600).
             */
            stream_idle_s: number;
            /**
             * Format: int64
             * @description Streams one user may run at once (1 to 10).
             */
            stream_per_user: number;
            /**
             * Format: int64
             * @description Streams the server runs at once, all users together (1 to 32).
             */
            stream_total: number;
        };
        StreamSettingsPatch: {
            cast_http?: boolean | null;
            convert_video?: boolean | null;
            /** Format: int64 */
            download_limit_mbps?: number | null;
            grab_check?: boolean | null;
            /** Format: int64 */
            library_check_days?: number | null;
            /**
             * Format: int64
             * @description A proxy id sets it, `null` goes direct, absent keeps it.
             */
            proxy_id?: number | null;
            /** Format: int64 */
            serve_limit_mbps?: number | null;
            /** Format: int64 */
            stream_detach_s?: number | null;
            /** Format: int64 */
            stream_idle_s?: number | null;
            /** Format: int64 */
            stream_per_user?: number | null;
            /** Format: int64 */
            stream_total?: number | null;
        };
        /** @description When a step began, in milliseconds since the stream was started. */
        StreamStep: {
            /** Format: int64 */
            at_ms: number;
            phase: string;
        };
        StreamSubtitle: {
            default: boolean;
            /** @description A subtitle file of the release, not a track of the video file (§38). */
            external: boolean;
            forced: boolean;
            index: number;
            language: string;
            name: string;
        };
        /** @description What a stage has got through; `total` is 0 when it cannot be counted. */
        StreamWork: {
            /** Format: int64 */
            done: number;
            /** Format: int64 */
            total: number;
            /** @description `files`, `volumes`, `password`, `contents`, `articles`, `speed` or `index`. */
            what: string;
        };
        StuckCause: {
            /** @description A search cannot fix these: something has to change first. */
            blocked: boolean;
            /**
             * @description `looping`, `given_up`, `untagged_audio`, `no_release`, `long_shot`, `not_hunted`, `waiting`,
             *     `due`, `in_progress`, or for a finding a search cannot fix its `blocked_reason`.
             */
            cause: string;
            items: number;
            /**
             * Format: int64
             * @description Searches spent on these findings since they opened.
             */
            searches: number;
            /** @description Movies and series. */
            titles: number;
        };
        StuckOut: {
            /** @description Every cause there is, most findings first. */
            causes: components["schemas"]["StuckCause"][];
            next_offset?: number | null;
            /** @description The titles of the `cause` asked for, most findings first. */
            titles: components["schemas"]["StuckTitle"][];
            /** @description Open findings nobody ignored. */
            total: number;
        };
        StuckTitle: {
            /** Format: int64 */
            instance_id: number;
            instance_name: string;
            /** @description The findings' item ids, at most 1000: what `POST /items/actions` takes. */
            item_ids: number[];
            /** @description Findings of the title with this cause. */
            items: number;
            /** Format: int64 */
            last_searched_at?: number | null;
            /** @description `movie` or `series`. */
            media: string;
            /** Format: int64 */
            searches: number;
            /** @description Seasons they are in. */
            seasons: number[];
            /** Format: int64 */
            series_arr_id?: number | null;
            title: string;
            /** @description Of them, files whose audio names no language (`PUT /items/{id}/audio-language`). */
            untagged: number;
            /** Format: int64 */
            year?: number | null;
        };
        SubCategoryOut: {
            /** Format: int32 */
            id: number;
            name: string;
        };
        SubCue: {
            /** Format: int64 */
            end_ms: number;
            /** Format: int64 */
            start_ms: number;
            /** @description Cleaned cue text: only `<i>`, `<b>`, `<u>` and the entities `&amp; &lt; &gt;` are markup. */
            text: string;
        };
        /** @enum {string} */
        SubSource: "embedded" | "external" | "any";
        SubtitleFile: {
            /** @description On the playlist's timeline, like the cues of the stream's own tracks. */
            cues: components["schemas"]["SubCue"][];
            forced: boolean;
            /**
             * Format: int64
             * @description Set once it is saved with the library entry.
             */
            id?: number | null;
            language: string;
            name: string;
        };
        /** @enum {string} */
        SubtitleFix: "report" | "search" | "bazarr";
        SubtitleRule: {
            all_of?: string[] | null;
            any_of?: string[] | null;
            forced?: components["schemas"]["Forced"];
            sdh?: components["schemas"]["Sdh"];
            source?: components["schemas"]["SubSource"];
        };
        Suggestion: {
            in_library: boolean;
            /** @description Regular seasons TVDB lists for the series. */
            seasons: number;
            title: string;
            /** Format: int64 */
            tvdb_id: number;
            /** Format: int64 */
            year?: number | null;
        };
        SyncEntryOut: {
            action: string;
            error?: string | null;
            name: string;
            ok: boolean;
        };
        /** @enum {string} */
        SyncLevel: "off" | "add_remove" | "full";
        SyncPreview: {
            actions: components["schemas"]["PlannedAction"][];
            /** @description Entries predatarr manages that already are as wanted. */
            in_sync: number;
            /** @description The instance's level; at `off` the actions show what `full` would do. */
            level: components["schemas"]["SyncLevel"];
            /** @description Names of the *arr's entries predatarr did not create. It never touches them. */
            unmanaged: string[];
        };
        SyncReport: {
            /** Format: int64 */
            duration_ms: number;
            extras_failed: number;
            extras_fetched: number;
            /** @description Sonarr series whose episodes could not be fetched (their items were kept). */
            failed_series: number;
            held?: components["schemas"]["HeldLibrary"] | null;
            items: number;
            /** @description Records that failed validation and were skipped. */
            skipped: number;
            version: string;
        };
        SyncResultOut: {
            created: number;
            deleted: number;
            entries: components["schemas"]["SyncEntryOut"][];
            failed: number;
            updated: number;
        };
        SyncRun: {
            /** @description Needed when the sync would delete more than half of the managed entries. */
            confirm_deletes?: boolean;
        };
        SyncSettingsIn: {
            /** Format: int64 */
            drift_check_hours?: number;
            level: components["schemas"]["SyncLevel"];
            /** @description Required unless the level is `off`. */
            proxy_url?: string | null;
            purge_before_hunt?: boolean;
        };
        SyncSettingsOut: {
            /** Format: int64 */
            drift_check_hours: number;
            last_result?: unknown;
            /** Format: int64 */
            last_run_at?: number | null;
            level: components["schemas"]["SyncLevel"];
            /** @description The origin the *arr reaches predatarr at, e.g. `https://predatarr:9797`. */
            proxy_url?: string | null;
            /** @description Clear cached searches for an item right before a hunt searches for it. */
            purge_before_hunt: boolean;
        };
        SystemStatus: {
            /** @description The commit the image was built from (12 characters), when the build said. */
            commit?: string | null;
            /** Format: int64 */
            db_size_bytes: number;
            disk?: components["schemas"]["Disk"] | null;
            integrity?: components["schemas"]["Integrity"] | null;
            /** @description A database check is running now. */
            integrity_running: boolean;
            /** @description Background jobs with their last and next run. */
            jobs: components["schemas"]["JobOut"][];
            /** @description Copies of the database kept from before schema changes, newest first. */
            migration_snapshots: components["schemas"]["SnapshotOut"][];
            /** @description How many problems `/system/problems` lists. */
            problems: number;
            /**
             * @description The last starts of the server, this one first, each with how it ended: `stopped` by itself,
             *     `failed` with an error, with a `panic`, or `lost` (killed, out of memory, power loss). At most 10.
             */
            runs: components["schemas"]["Run"][];
            /**
             * Format: int64
             * @description The newest database migration applied.
             */
            schema_version: number;
            /** Format: int64 */
            uptime_seconds: number;
            version: string;
        };
        TagFilter: {
            /** @default [] */
            exclude_any: string[];
            /** @default [] */
            include_any: string[];
            /**
             * Format: int32
             * @description Tags ranked below this (0–100) are ignored.
             * @default 60
             */
            min_rank: number;
        };
        TagOut: {
            /** Format: int64 */
            id: number;
            label: string;
        };
        TagRank: {
            /** @description Adult tags are used for filtering only and never shown. */
            adult?: boolean;
            name: string;
            /**
             * Format: int32
             * @description 0–100: how central the tag is to the show (AniList).
             */
            rank: number;
        };
        TagRule: {
            series_type?: components["schemas"]["SeriesType"] | null;
            /** Format: int64 */
            tag_id: number;
            /**
             * Format: int64
             * @description `null` excludes items with this tag.
             */
            target_id?: number | null;
        };
        TargetBudget: {
            /**
             * Format: int64
             * @description Findings hunts fixed in the same days.
             */
            fixed: number;
            /** @description `null` for a target that was deleted. */
            name?: string | null;
            /**
             * Format: int64
             * @description Findings open now.
             */
            open: number;
            /**
             * Format: double
             * @description Searches, each hunt's split evenly over its items.
             */
            searches: number;
            /**
             * Format: double
             * @description Its share of the searches, 0 – 1.
             */
            share: number;
            /** Format: int64 */
            target_id?: number | null;
        };
        TargetDef: {
            accept: components["schemas"]["Alternative"][];
            hunt?: components["schemas"]["HuntOverrides"] | null;
            name: string;
            quality?: components["schemas"]["QualityRule"];
            undetermined_audio?: components["schemas"]["UndeterminedAudio"];
            undetermined_subtitles?: components["schemas"]["UndeterminedSubtitles"] | null;
            /**
             * Format: int32
             * @description Keep hunting until alternative 1–N passes. A file that passes only a
             *     later alternative is kept but stays an upgrade candidate. `None`: any
             *     alternative is enough.
             */
            upgrade_until?: number | null;
        };
        TargetOut: {
            definition: components["schemas"]["TargetDef"];
            /** Format: int64 */
            id: number;
            name: string;
            /** Format: int64 */
            updated_at: number;
            /** @description Instances whose assignments use this target. */
            used_by: number[];
        };
        TargetOutcome: {
            /**
             * Format: int64
             * @description Open findings the hunt has given up on.
             */
            exhausted: number;
            /** Format: int64 */
            fixed: number;
            /**
             * Format: int64
             * @description Open findings the hunt leaves alone because their imports never fixed them (upgrade loops).
             */
            looping: number;
            /** @description `null` for a target that was deleted. */
            name?: string | null;
            /** Format: int64 */
            open: number;
            /**
             * Format: int64
             * @description Searches over all these findings.
             */
            searches: number;
            /** Format: int64 */
            target_id?: number | null;
            /**
             * Format: int64
             * @description Searches spent on findings that are still open.
             */
            unresolved_searches: number;
        };
        TargetRef: {
            /** Format: int64 */
            id: number;
            name: string;
        };
        TestOut: {
            /**
             * Format: int64
             * @description Milliseconds to connect, verify the certificate and log in.
             */
            login_ms?: number | null;
            /** @description What happened, in words that are safe to show. */
            message: string;
            ok: boolean;
            /**
             * Format: int64
             * @description Milliseconds for one command round trip (`DATE`).
             */
            round_trip_ms?: number | null;
        };
        TestResult: {
            code?: string | null;
            message?: string | null;
            ok: boolean;
            version?: string | null;
        };
        TimeToFix: {
            by_kind: components["schemas"]["KindTime"][];
            /**
             * Format: int64
             * @description Fixes in the range.
             */
            count: number;
            /** Format: int64 */
            median_secs?: number | null;
            /** Format: int64 */
            p90_secs?: number | null;
        };
        TitleDetail: components["schemas"]["TitleItem"] & {
            aliases: components["schemas"]["AliasOut"][];
        };
        TitleItem: {
            /**
             * Format: int64
             * @description How many alternative titles in the instance's languages are known (the original-language
             *     title is not counted): the ones its dialog lists.
             */
            alias_count: number;
            /** @description The best alternative title: the user's own, else an official one (German first). */
            best_title?: string | null;
            /** Format: int64 */
            id: number;
            /** Format: int64 */
            imdb_id?: number | null;
            /** Format: int64 */
            instance_id: number;
            /** @description `movie` or `series`. */
            kind: string;
            /** @description `resolved` (has an alternative title) or `gap`. */
            status: string;
            title: string;
            /** Format: int64 */
            tmdb_id?: number | null;
            /** Format: int64 */
            tvdb_id?: number | null;
            /** Format: int64 */
            year?: number | null;
        };
        TitleList: {
            items: components["schemas"]["TitleItem"][];
            /** Format: int64 */
            total: number;
        };
        /**
         * @description What the proxy does with releases that carry a library item's alias
         *     (docs/specs/language-titles.md §6.6).
         * @enum {string}
         */
        TitleRewrite: "off" | "log" | "on";
        TitleYield: {
            /**
             * Format: int64
             * @description The days the rows cover.
             */
            days: number;
            rows: components["schemas"]["TitleYieldRow"][];
            settings: components["schemas"]["TitleYieldSettings"];
        };
        /** @description One link (instance and indexer) and the source of the title searched for. */
        TitleYieldRow: {
            /**
             * Format: int64
             * @description Releases they brought that the *arr's own search did not.
             */
            fresh: number;
            /**
             * Format: int64
             * @description Of those, grabbed by the *arr.
             */
            grabs: number;
            indexer: string;
            /** Format: int64 */
            indexer_id: number;
            instance: string;
            /** Format: int64 */
            instance_id: number;
            /**
             * Format: int64
             * @description Extra searches run.
             */
            queries: number;
            /**
             * Format: int64
             * @description Of those, sent on after the release filter.
             */
            sent: number;
            /** @description `library` (the *arr's own title), `arr`, `imdb`, `wikidata` or `manual`. */
            source: string;
            /** @description Stopped now: its source is switched off, or trimming found it never paid off here. */
            stopped: boolean;
        };
        /** @description The switches on the extra searches by what they bring. */
        TitleYieldSettings: {
            /**
             * Format: int64
             * @description Releases grabbed below which it counts as never paying off (1 – 1000).
             */
            min_grabs: number;
            /**
             * Format: int64
             * @description Extra searches a source on a link must have run before it can be stopped (20 – 100000).
             */
            min_queries: number;
            /** @description Sources whose extra searches never run: any of `library`, `arr`, `imdb`, `wikidata`, `manual`. */
            off_sources: string[];
            /** @description Stop the extra searches of a source on a link where it never paid off. Off by default. */
            trim: boolean;
            /**
             * Format: int64
             * @description Days the numbers cover (7 – 90).
             */
            window_days: number;
        };
        Titles: {
            english?: string | null;
            native?: string | null;
            romaji?: string | null;
        };
        /** @description The "why" behind a finding, shown in the item drawer. */
        Trace: {
            accept?: components["schemas"]["Tri"] | null;
            alternatives?: components["schemas"]["AlternativeTrace"][];
            /** @description Why an item is excluded: `tag`, `unmonitored`, `unreleased`. */
            excluded?: string | null;
            /** @description The file has no mediaInfo; a rescan may fill it in. */
            media_info_missing?: boolean;
            preferred?: components["schemas"]["Tri"] | null;
            quality?: components["schemas"]["QualityTrace"] | null;
            /**
             * @description Unclear subtitle data alone decides the status: with that data clear, the item would be ok
             *     if the subtitles are there and a violation if they are not.
             */
            subtitles_unclear?: boolean;
            /**
             * Format: int32
             * @description The target's `upgrade_until`, when set.
             */
            upgrade_until?: number | null;
        };
        /** @description One rule-trace line: the rule and its outcome (`match` or a miss code). */
        TraceLine: {
            result: string;
            rule: string;
            /** Format: int64 */
            rule_id: number;
        };
        /** @description One raw value plus its meaning, as stored for the UI ("raw tag → normalized"). */
        Track: {
            /** @description The file does not say: a person set `lang` for the title's untagged audio (SPEC §4.4.1). */
            declared?: boolean;
            /** @description `None` = undetermined. */
            lang?: string | null;
            raw: string;
        };
        /** @enum {string} */
        Tri: "pass" | "fail" | "unknown";
        TwoFactorChallenge: {
            /** @description Hand this back with the code. Good for one sign-in. */
            challenge: string;
            /** Format: int64 */
            expires_in: number;
        };
        /** @description The password and a current code, or a recovery code. */
        TwoFactorConfirm: {
            code: string;
            password: string;
        };
        TwoFactorEnableRequest: {
            code: string;
        };
        TwoFactorLogin: {
            challenge: string;
            /** @description The six digits from the app, or a recovery code. */
            code: string;
        };
        TwoFactorSetup: {
            /** @description The link as a QR code: one string of `0` and `1` per row. */
            qr: string[];
            /** @description The secret in base32, for typing into an app. */
            secret: string;
            /** @description The `otpauth://` link. */
            uri: string;
        };
        TwoFactorSetupRequest: {
            password: string;
        };
        TwoFactorStatus: {
            enabled: boolean;
            /** Format: int64 */
            enabled_at?: number | null;
            /** Format: int64 */
            recovery_codes_left: number;
        };
        TypeDefault: {
            series_type: components["schemas"]["SeriesType"];
            /**
             * Format: int64
             * @description `null` excludes series of this type.
             */
            target_id?: number | null;
        };
        /** @enum {string} */
        UndeterminedAudio: "unknown" | "assume_original" | "fail";
        /**
         * @description What a subtitle language counts as when nothing matched it but the subtitle data is unclear: an
         *     embedded track without a language tag (`und`), an external file whose name names none, or
         *     external subtitles not read yet.
         * @enum {string}
         */
        UndeterminedSubtitles: "unknown" | "fail";
        Unsupported: {
            count: number;
            implementation: string;
        };
        UpdateUser: {
            /** @description A new password (12–256 characters). Every session of the user ends, except the caller's own. */
            password?: string | null;
            role?: components["schemas"]["Role"] | null;
            /** @description A new name (1–256 characters from A–Z, a–z, 0–9, `.`, `_`, `-`, `@`, `+`). */
            username?: string | null;
        };
        /** @description An item's imports without a fix, and whether they took it out of the hunt. */
        UpgradeLoop: {
            /** @description What to look at to end the loop, when the imports point at something. */
            advice?: string | null;
            /** @description Groups left out for the title because of this loop and still in force. */
            blocked: components["schemas"]["BlockedGroup"][];
            /** @description The newest imports, newest first (at most 20). */
            grabs: components["schemas"]["LoopImport"][];
            /**
             * Format: int64
             * @description Imports without a fix that count towards a loop (since the finding opened, or the last
             *     retry or reset).
             */
            imports: number;
            /**
             * Format: int64
             * @description When the item was taken out of the hunt as a loop; `None` while it is not looping.
             */
            looped_at?: number | null;
            /**
             * Format: int64
             * @description When it is hunted again; `None` when it is not looping or `loop_retry_after` is 0 (never).
             */
            retry_at?: number | null;
            /** @description What the imports have in common, in one sentence. */
            summary: string;
            /**
             * Format: int32
             * @description The instance's `loop_imports`: this many make a loop (0 = loops are never flagged).
             */
            threshold: number;
        };
        UploadIn: {
            /** @description The file in hex, 1 MiB at most: `.srt`, `.vtt`, `.ass` or `.ssa`. */
            data: string;
            /** @description The file's name, for its format and language: up to 255 characters. It is not kept. */
            name: string;
            /** @description Keep it with the library entry that holds this stream's NZB (at most 8 per entry). */
            save?: boolean;
        };
        UsageDay: {
            /**
             * Format: int64
             * @description Answers served from the cache.
             */
            cache_hits: number;
            /**
             * Format: int64
             * @description Start of the UTC day (Unix seconds).
             */
            day_start: number;
            /** Format: int64 */
            errors: number;
            /**
             * Format: int64
             * @description Usenet releases checked for completeness before the *arr got them, refused as incomplete, and
             *     let through unchecked (spec §5.8).
             */
            grab_checks: number;
            /**
             * Format: int64
             * @description Grabs refused for the download limit that another linked indexer served (spec §5.9).
             */
            grab_elsewhere: number;
            /** Format: int64 */
            grab_incomplete: number;
            /** Format: int64 */
            grab_unchecked: number;
            /**
             * Format: int64
             * @description Release files fetched from the indexer.
             */
            grabs: number;
            /**
             * Format: int64
             * @description Queries that reached the indexer.
             */
            queries: number;
            /**
             * Format: int64
             * @description Older answers served because the indexer failed.
             */
            stale_served: number;
        };
        UsageOut: {
            days: components["schemas"]["UsageDay"][];
            /** Format: int64 */
            grabs_per_day?: number | null;
            /** Format: int64 */
            queries_per_day?: number | null;
        };
        UsenetStatus: {
            /** @description Connections are set up on the first stream. */
            built: boolean;
            /** Format: int64 */
            built_at?: number | null;
            /** @description Newest first, since the server last started: this is kept in memory only. */
            ended: components["schemas"]["StreamRow"][];
            fetch?: components["schemas"]["FetchStatus"] | null;
            /** @description The connections use the provider settings saved now; if not, the next start renews them. */
            matches_settings: boolean;
            providers: components["schemas"]["ProviderStatus"][];
            running: components["schemas"]["StreamRow"][];
            streams_per_user: number;
            streams_total: number;
        };
        UserInfo: {
            /** Format: int64 */
            created_at: number;
            /** @description The signed-in user making this request. */
            current: boolean;
            /** Format: int64 */
            id: number;
            /**
             * Format: int64
             * @description `null` for a user who has not signed in since this was recorded.
             */
            last_login_at?: number | null;
            /**
             * Format: int64
             * @description Passkeys the user can sign in with.
             */
            passkeys: number;
            role: components["schemas"]["Role"];
            /**
             * Format: int64
             * @description Sessions open now.
             */
            sessions: number;
            two_factor: boolean;
            username: string;
        };
        WaiverIn: {
            /**
             * @description Accept the current file as it is: it holds until the file changes. Left off, a Bazarr
             *     confirmation of the current file stays; `DELETE` removes it with the rest.
             */
            accept_file?: boolean;
            /** @description Kinds the hunt leaves alone for good: `quality`, `audio`, `subtitle`. */
            kinds?: string[];
            /** @description At most 200 characters. */
            note?: string | null;
        };
        WaiverOut: {
            /** @description The current file is accepted as it is. */
            accepted_file: boolean;
            /** @description Kinds waived while the current file stays; every kind when the file is accepted. */
            file_kinds: string[];
            /**
             * @description Who waived for the file: `user`, or `bazarr` (it confirmed subtitles the *arr data left
             *     unclear).
             */
            file_source?: string | null;
            /** @description Kinds the hunt leaves alone for good: `quality`, `audio`, `subtitle`. */
            kinds: string[];
            note?: string | null;
            /** Format: int64 */
            updated_at: number;
        };
        WaiverState: {
            waiver?: components["schemas"]["WaiverOut"] | null;
        };
        WatchedIn: {
            watched: boolean;
        };
        WebhookEntry: {
            /**
             * Format: int64
             * @description The *arr's id of the entry.
             */
            arr_id?: number | null;
            /** @description The *arr's message or an error code from the last sync. */
            last_error?: string | null;
            /** Format: int64 */
            last_synced_at?: number | null;
            /**
             * @description `off`, `pending` (on, not synced yet), `synced`, `missing` (synced, but the *arr has no
             *     entry) or `error`.
             */
            state: string;
        };
        WebhookIn: {
            /** @description The address the *arr reaches predatarr at; also index sync's. Left out: unchanged. */
            address?: string | null;
            level: components["schemas"]["WebhookLevel"];
        };
        /** @enum {string} */
        WebhookLevel: "off" | "on";
        WebhookOut: {
            /** @description The address the *arr reaches predatarr at (shared with index sync). */
            address?: string | null;
            entry: components["schemas"]["WebhookEntry"];
            /** Format: int64 */
            events_ignored: number;
            /** Format: int64 */
            events_received: number;
            /** @description What the *arr calls: `<address>/hooks/<instance id>`. */
            hook_url?: string | null;
            /** Format: int64 */
            last_event_at?: number | null;
            last_event_type?: string | null;
            /** Format: int64 */
            last_test_at?: number | null;
            level: components["schemas"]["WebhookLevel"];
            /** Format: int64 */
            rotated_at?: number | null;
            secret_set: boolean;
        };
        WebhookPreview: {
            /** @description `create`, `update`, `delete` or `none`. */
            action: string;
            /** @description Why nothing can be done: `address_required` or `name_taken`. */
            blocked?: string | null;
            /** @description Fields an update would change (`password` when the secret changed). */
            changes: string[];
            /** @description Names of the *arr's connections predatarr did not make. It never touches them. */
            unmanaged: string[];
        };
        WebhookSyncOut: {
            /** @description `create`, `update`, `delete` or `none`. */
            action: string;
            /** Format: int64 */
            arr_id?: number | null;
            /** @description The *arr's message when it refused the write. */
            error?: string | null;
            ok: boolean;
        };
        /**
         * @description How the hunt schedule window applies (SPEC §5.6).
         * @enum {string}
         */
        WindowMode: "always" | "only_within" | "never_within";
    };
    responses: never;
    parameters: never;
    requestBodies: never;
    headers: never;
    pathItems: never;
}
export type $defs = Record<string, never>;
export interface operations {
    list_ai_keys: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ApiKeyInfo"][];
                };
            };
        };
    };
    create_ai_key: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["CreateApiKey"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CreatedApiKey"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_ai_key: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_api_keys: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ApiKeyInfo"][];
                };
            };
        };
    };
    create_api_key: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["CreateApiKey"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CreatedApiKey"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_api_key: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_audit: {
        parameters: {
            query?: {
                /**
                 * @description Only actions that start with this text (1–64 of `a-z 0-9 _ .`): `login`, `nzb_library.`,
                 *     `queue_action_approved`.
                 */
                action?: string;
                /** @description Only this actor, exactly: `predatarr` or `user:<name>` (1–300 characters). */
                actor?: string;
                /** @description Only entries at or after this Unix time. */
                since?: number;
                /** @description Return entries older than this id. */
                before?: number;
                /** @description 1–500, default 100. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["AuditEntry"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    two_factor_status: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TwoFactorStatus"];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    two_factor_disable: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["TwoFactorConfirm"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    two_factor_enable: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["TwoFactorEnableRequest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RecoveryCodes"];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    two_factor_recovery_codes: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["TwoFactorConfirm"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RecoveryCodes"];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    two_factor_setup: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["TwoFactorSetupRequest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TwoFactorSetup"];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    login: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["LoginRequest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Me"];
                };
            };
            /** @description The password was right; a code comes next */
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TwoFactorChallenge"];
                };
            };
            401: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    login_code: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["TwoFactorLogin"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Me"];
                };
            };
            401: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    logout: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
        };
    };
    me: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Me"];
                };
            };
        };
    };
    list_passkeys: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PasskeyOut"][];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    passkey_login: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PasskeyLogin"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Me"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            401: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    passkey_login_options: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PasskeyGetOptions"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    passkey_register: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PasskeyRegister"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PasskeyOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    passkey_register_options: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PasskeyOptionsRequest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PasskeyCreateOptions"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_passkey: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    rename_passkey: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PasskeyRename"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    change_password: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PasswordChange"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            403: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    export_config: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ConfigBackup"];
                };
            };
        };
    };
    restore_config: {
        parameters: {
            query?: {
                /** @description Validate and report without changing anything. */
                dry_run?: boolean;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ConfigBackup"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RestoreReport"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    download_database: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description A SQLite database file */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/octet-stream": unknown;
                };
            };
        };
    };
    get_schedule: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SnapshotSchedule"];
                };
            };
        };
    };
    put_schedule: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["Schedule"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SnapshotSchedule"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    take_snapshot: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SnapshotSchedule"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    download_snapshot: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                name: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description A SQLite database file */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/octet-stream": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_snapshot: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                name: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    cache_stats: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CacheOut"];
                };
            };
        };
    };
    purge_cache: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PurgeIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PurgeOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_cache_settings: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["CacheSettingsIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CacheSettingsOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_clients: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ClientOut"][];
                };
            };
        };
    };
    create_client: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ClientIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ClientCreated"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_client: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ClientIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ClientOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_client: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    rotate_client: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ClientCreated"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    collections: {
        parameters: {
            query?: {
                /** @description What is missing in this Radarr; default: in all of them. */
                instance?: number;
                /**
                 * @description Only series whose name, or the name of one of their films, contains this text (at most 200
                 *     characters).
                 */
                q?: string;
                /** @description Count films that are not out yet as missing too. Default off. */
                upcoming?: boolean;
                /** @description `missing` (default: the fewest missing parts first) or `title`. */
                sort?: string;
                /** @description Series to skip, from `next_offset`. */
                offset?: number;
                /** @description Series per page: 1–100, default 30. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CollectionsOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_actions: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["DiscoveryActions"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DiscoveryActionResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_list_candidates: {
        parameters: {
            query?: {
                /** @description Comma-separated decision states. */
                state?: string;
                rule?: number;
                catalog?: components["schemas"]["Catalog"];
                format?: string;
                mapped?: boolean;
                /** @description Title search, ≤ 200 characters. */
                q?: string;
                /** @description Inclusive start-date bounds as `YYYYMMDD` (unknown parts `00`). */
                from?: number;
                to?: number;
                cursor?: string;
                /** @description 1 – 500 (default 100). */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CandidatePage"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_get_candidate: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                /** @description AniList id */
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CandidateDetail"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_candidate_cover: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                /** @description AniList id */
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/jpeg": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_tmdb_suggestions: {
        parameters: {
            query: {
                instance_id: number;
            };
            header?: never;
            path: {
                /** @description AniList id */
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["MovieSuggestion"][];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_tvdb_suggestions: {
        parameters: {
            query: {
                instance_id: number;
            };
            header?: never;
            path: {
                /** @description AniList id */
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Suggestion"][];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_radarr_options: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SonarrOptions"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_list_rules: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RuleOut"][];
                };
            };
        };
    };
    discovery_create_rule: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["RuleIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RuleOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_preview_rule: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["RulePreviewIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RulePreview"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_get_rule: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RuleOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_update_rule: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["RuleIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RuleOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_delete_rule: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_run_now: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_get_settings: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DiscoverySettings"];
                };
            };
        };
    };
    discovery_patch_settings: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": Record<string, never>;
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DiscoverySettings"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_sonarr_options: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SonarrOptions"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    discovery_status: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DiscoveryStatus"];
                };
            };
        };
    };
    list_download_clients: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DownloadClientOut"][];
                };
            };
        };
    };
    create_download_client: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["DownloadClientIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DownloadClientOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_download_client: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["DownloadClientIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DownloadClientOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_download_client: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_download_client: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SendTestResult"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    events: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description Server-sent events */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "text/event-stream": unknown;
                };
            };
        };
    };
    delete_group_block: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    health: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Health"];
                };
            };
        };
    };
    list_hunts: {
        parameters: {
            query?: {
                instance?: number;
                /** @description Only hunts that covered this item. */
                item?: number;
                /** @description Comma-separated hunt states. */
                state?: string;
                /** @description Return hunts older than this id. */
                before?: number;
                /** @description 1–200, default 50. */
                limit?: number;
                /** @description How many items of each hunt to name, 0–25 (default). `item_count` always tells them all. */
                items?: number;
                /** @description `auto` or `manual`. */
                trigger?: string;
                /** @description Comma-separated *arr commands (`MoviesSearch`, `SeasonSearch`, …), at most 8. */
                command?: string;
                /** @description Only hunts created at or after this Unix time (seconds). */
                since?: number;
                /**
                 * @description `true`: hunts that grabbed a release; `false`: hunts that recorded grabbing none (older
                 *     hunts that recorded nothing match neither).
                 */
                grabbed?: boolean;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["HuntOut"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_indexers: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["IndexerOut"][];
                };
            };
        };
    };
    create_indexer: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["IndexerIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["IndexerOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    indexer_answers: {
        parameters: {
            query?: {
                /** @description Hours to cover, ending with the current hour (UTC): 1–720, default 24. */
                hours?: number;
                /** @description Only answers to this instance; default all. */
                instance?: number;
                /** @description Only answers for this indexer; default all. */
                indexer?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["AnswersOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    bulk_indexers: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["IndexerBulk"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["IndexerBulkResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    indexer_overlap: {
        parameters: {
            query?: {
                /** @description Days to cover, ending now: 1–365, default 30. */
                days?: number;
                /** @description Only downloads of this instance; default all. */
                instance?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["OverlapOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    indexer_requests: {
        parameters: {
            query?: {
                /** @description Only requests for this indexer. */
                indexer?: number;
                /** @description Only requests from this instance. */
                instance?: number;
                /** @description `caps`, `rss`, `search` or `grab`. */
                kind?: string;
                /**
                 * @description `arr` (Radarr or Sonarr asked), `prefetch` (predatarr's own RSS fetch) or `manual` (a
                 *     search or download from the manual search page). `client` (a tool with a client key).
                 */
                source?: string;
                /** @description `hit`, `miss`, `coalesced`, `stale` or `error`. */
                origin?: string;
                /**
                 * @description Only answers that brought a release with this text in its title, as the indexer named it or
                 *     as the *arr got it (1–200 characters). Searches what each *arr request got (§8.6), which is
                 *     kept for the newest 3 000 requests of the last 7 days.
                 */
                release?: string;
                /**
                 * @description Only failed requests with one of these error codes, comma-separated (at most 8), e.g.
                 *     `indexer_error,indexer_timeout`.
                 */
                error?: string;
                /**
                 * @description Leaves out failed requests with one of these error codes, comma-separated (at most 8), e.g.
                 *     `query_limit_reached`: one indexer out of budget otherwise fills `origin=error`.
                 */
                skip_error?: string;
                /** @description Only requests from this Unix second on. */
                since?: number;
                /** @description Only requests older than this id: pass the last page's `next_before`. */
                before?: number;
                /** @description 1–500, default 100. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RequestsOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    arr_request: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ArrRequestOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    indexer_stats: {
        parameters: {
            query?: {
                /** @description How many days back, 1–365 (default 30). */
                days?: number;
                /**
                 * @description Hours to cover instead of days, ending with the current hour (UTC): 1–168. Each entry of
                 *     `days` is then one hour.
                 */
                hours?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StatsOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_indexer: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["IndexerTest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["IndexerTestResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_indexer: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["IndexerOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_indexer: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["IndexerIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["IndexerOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_indexer: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    reset_learned_limit: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["IndexerOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    indexer_usage: {
        parameters: {
            query?: {
                /** @description How many days back, 1–365 (default 30). */
                days?: number;
            };
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["UsageOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_instances: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["InstanceOut"][];
                };
            };
        };
    };
    create_instance: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["InstanceCreate"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["InstanceOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_draft: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ConnectionTest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TestResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["InstanceOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["InstancePatch"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["InstanceOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    accept_library: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_assignments: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Assignments"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_assignments: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["Assignments"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Assignments"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_bazarr: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["BazarrOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_bazarr: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["BazarrPut"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["BazarrOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_bazarr: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_bazarr: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["BazarrTest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["BazarrTestResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_delay: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DelayOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    apply_delay: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["DelayApply"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DelayOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    remove_delay: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DelayOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    detach_preview: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DetachReport"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    detach_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DetachReport"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_extra_files: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ExtraFilesOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    fix_extra_files: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ExtraFilesFix"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ExtraFilesOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    undo_extra_files: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ExtraFilesOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_formats: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["FormatsOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    apply_formats: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["FormatsApply"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["FormatsOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    remove_formats: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["FormatsOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_group_blocks: {
        parameters: {
            query?: {
                /** @description Rows a page, 1 – 200; 5 when left out. */
                limit?: number | null;
                offset?: number | null;
            };
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["GroupBlockList"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    instance_health: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["HealthOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    hunt_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_sync_settings: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SyncSettingsOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_sync_settings: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SyncSettingsIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SyncSettingsOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    run_sync: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SyncRun"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SyncResultOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    sync_preview: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SyncPreview"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_links: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LinkOut"][];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_link: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
                indexer_id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["LinkIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LinkOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_link: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
                indexer_id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    pause_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["InstanceOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    instance_preflight: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PreflightReport"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_propers: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PropersOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    fix_propers: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PropersFix"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PropersOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    undo_propers: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PropersOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    proxy_key_status: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProxyKeyStatus"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    rotate_proxy_key: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: {
            content: {
                "application/json": components["schemas"]["ProxyKeyRotate"] | null;
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProxyKeyOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_queue_client: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["QueueClientOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_queue_client: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["QueueClientIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["QueueClientOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    scan_queue: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    filter_report: {
        parameters: {
            query?: {
                /** @description Days of counters, 1 – 90 (default 30). */
                days?: number | null;
            };
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["FilterReport"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    filter_diagnostics: {
        parameters: {
            query?: {
                /**
                 * @description Include the examples of every key starting with this (e.g. `format:12`, `quality:`,
                 *     `route:score`), at most 100 bytes.
                 */
                samples?: string;
                /** @description How many of the last unsure releases to include, 0 – 50 (default 10). */
                recent?: number;
            };
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["FilterDiagReport"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    filter_explain: {
        parameters: {
            query: {
                /** @description The release title as the *arr would receive it (after a rename), at most 512 bytes. */
                title: string;
                /** @description Size in bytes (0 or absent: unknown). */
                size?: number | null;
                /** @description The predatarr indexer it came from, for its protocol and multi-language setting. */
                indexer?: number | null;
                /**
                 * @description The Torznab query the *arr sent (as the request log shows it, e.g.
                 *     `t=tvsearch&tvdbid=1&season=1&ep=2`); absent: an RSS poll.
                 */
                query?: string | null;
            };
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Explanation"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    filter_rules: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["FilterRules"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    reset_exhausted: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ResetExhaustedResult"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    resume_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["InstanceOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_series_ignore: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
                series: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SeriesIgnoreIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SeriesIgnoreOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_series_ignore: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
                series: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    sync_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    instance_tags: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TagOut"][];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_instance: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TestResult"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_webhook: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["WebhookOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_webhook: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["WebhookIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["WebhookOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    webhook_preview: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["WebhookPreview"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    rotate_webhook: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["WebhookSyncOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    sync_webhook: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["WebhookSyncOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_items: {
        parameters: {
            query?: {
                instance?: number;
                /** @description Comma-separated: excluded, ignored, missing, violation, unknown, ok. */
                status?: string;
                /** @description Comma-separated violation kinds: missing, quality, audio, subtitle. */
                kind?: string;
                /** @description `movie` or `episode`. */
                media?: string;
                audio_has?: string;
                audio_lacks?: string;
                sub_has?: string;
                sub_lacks?: string;
                quality?: string;
                target?: number;
                hunt_state?: string;
                blocked?: boolean;
                /**
                 * @description Comma-separated reasons a finding is blocked for: upgrades_disabled, profile_ignores_language,
                 *     cutoff_below_target, profile_language_rejects, no_dub, dub_refused_quality, dub_refused_score,
                 *     dub_refused_upgrade.
                 */
                blocked_reason?: string;
                /** @description Title search, at most 200 characters. */
                q?: string;
                /** @description Sonarr series id (with `instance`). */
                series?: number;
                /** @description `true`: only items whose status unclear subtitle data alone decides. */
                subs_unclear?: boolean;
                /** @description `title` (default), `-title`, `added`, `-added`, `last_searched`. */
                sort?: string;
                cursor?: string;
                /** @description 1–500, default 100. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ItemPage"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    item_actions: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ItemActions"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ActionResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    item_facets: {
        parameters: {
            query?: {
                instance?: number;
                /** @description Comma-separated: excluded, ignored, missing, violation, unknown, ok. */
                status?: string;
                /** @description Comma-separated violation kinds: missing, quality, audio, subtitle. */
                kind?: string;
                /** @description `movie` or `episode`. */
                media?: string;
                audio_has?: string;
                audio_lacks?: string;
                sub_has?: string;
                sub_lacks?: string;
                quality?: string;
                target?: number;
                hunt_state?: string;
                blocked?: boolean;
                /**
                 * @description Comma-separated reasons a finding is blocked for: upgrades_disabled, profile_ignores_language,
                 *     cutoff_below_target, profile_language_rejects, no_dub, dub_refused_quality, dub_refused_score,
                 *     dub_refused_upgrade.
                 */
                blocked_reason?: string;
                /** @description Title search, at most 200 characters. */
                q?: string;
                /** @description Sonarr series id (with `instance`). */
                series?: number;
                /** @description `true`: only items whose status unclear subtitle data alone decides. */
                subs_unclear?: boolean;
                /** @description `title` (default), `-title`, `added`, `-added`, `last_searched`. */
                sort?: string;
                cursor?: string;
                /** @description 1–500, default 100. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Facets"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    group_hunt: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["GroupHunt"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["GroupHuntResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    item_qualities: {
        parameters: {
            query?: {
                /** @description Only this instance's items. */
                instance?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["QualityCount"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    release_checks: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["BulkChecks"];
            };
        };
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["BulkChecksResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_item: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ItemDetail"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_audio_language: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["AudioLanguageIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["AudioLanguageOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_original_language: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["OriginalLanguageIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["OriginalLanguageOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    item_poster: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/jpeg": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    release_check: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CheckStarted"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    take_release: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ReleaseTaken"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_waiver: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["WaiverIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["WaiverState"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_waiver: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_kept_nzbs: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["KeptNzb"][];
                };
            };
        };
    };
    download_kept_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                key: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/x-nzb": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    save_kept_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                key: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description This NZB was already saved */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The library is full */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    stream_kept_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                key: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamInfo"];
                };
            };
            /** @description No usable Usenet provider is set up */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream limit is reached */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    languages: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LanguageOut"][];
                };
            };
        };
    };
    list_library: {
        parameters: {
            query?: {
                instance?: number;
                /** @description `movie` or `series`. */
                media?: string;
                /** @description Title search (alternate and local titles too), at most 200 characters. */
                q?: string;
                monitored?: boolean;
                /** @description Comma-separated: tba, announced, inCinemas, released, deleted, continuing, ended, upcoming. */
                status?: string;
                /** @description One genre, as the facets list it. */
                genre?: string;
                /** @description `complete`, `missing` (monitored, a wanted file is not on disk) or `none` (no file at all). */
                files?: string;
                /** @description A quality profile id (with `instance`). */
                profile?: number;
                /**
                 * @description `title` (default), `added`, `year`, `released`, `size`, `rating`; `-` before one reverses it.
                 *     `match` puts titles that start with `q` first and has no reverse.
                 */
                sort?: string;
                offset?: number;
                /** @description 1–500, default 120. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LibraryPage"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    library_facets: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LibraryFacets"];
                };
            };
        };
    };
    library_formats: {
        parameters: {
            query?: {
                /** @description Only this instance. */
                instance?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LibraryFormats"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    library_storage: {
        parameters: {
            query?: {
                /** @description Only this instance; default all. */
                instance?: number;
                /** @description `movie` or `series`. */
                media?: string;
                /** @description Only files of this quality, as `qualities` names it. */
                quality?: string;
                /** @description Only titles this target judges; `0` for titles without one. */
                target?: number;
                /** @description Only titles that contain this text (at most 200 characters). */
                q?: string;
                /** @description `size` (default), `rate` (most per hour of video) or `extra` (furthest above the usual size). */
                sort?: string;
                /** @description Titles to skip, from `next_offset`. */
                offset?: number;
                /** @description Titles per page: 1–200, default 50. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StorageOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_library_title: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LibraryDetail"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_dubs: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DubReport"];
                };
            };
            401: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_dubs: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["DubMark"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DubReport"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            401: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    library_image: {
        parameters: {
            query?: {
                /** @description The version from the title's `images`; with the current one the answer is cached for good. */
                v?: string;
            };
            header?: never;
            path: {
                id: number;
                /** @description poster, fanart, banner or clearlogo */
                cover: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/jpeg": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_title_original_language: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["OriginalLanguageIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["OriginalLanguageOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    refresh_library_title: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_logs: {
        parameters: {
            query?: {
                /** @description Minimum level: error, warn, info (default), debug, trace. */
                level?: string;
                /** @description Substring search, at most 200 characters. */
                q?: string;
                /** @description Only entries with a larger `seq`. */
                after?: number;
                /** @description Only entries with a smaller `seq`: the newest of them, to read what led up to an entry. */
                before?: number;
                /** @description 1–1000, default 200. */
                limit?: number;
                /**
                 * @description Only these modules: comma-separated target prefixes (`predatarr::usenet` covers
                 *     `predatarr::usenet::pool`), at most 8.
                 */
                target?: string;
                /** @description Leave these modules out, as `target` (e.g. a noisy dependency). */
                skip_target?: string;
                /** @description Only entries from this time on (Unix seconds). */
                since?: number;
                /** @description Only entries before this time (Unix seconds). */
                until?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LogEntry"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    download: {
        parameters: {
            query?: {
                /** @description Minimum level: error, warn, info (default), debug, trace. Stored logs hold warnings and errors only. */
                level?: string;
                /** @description Substring search, at most 200 characters. */
                q?: string;
                /** @description `ndjson` (default): one JSON object per line; or `text`. */
                format?: string;
                /** @description `memory` (default): the ring since the last start; or `stored`: warnings and errors kept in the database. */
                source?: string;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/x-ndjson": unknown;
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_level: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LogLevel"];
                };
            };
        };
    };
    put_level: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SetLogLevel"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LogLevel"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    stored: {
        parameters: {
            query?: {
                /** @description `error` or `warn` (default): the minimum level. */
                level?: string;
                q?: string;
                /** @description Only rows with a smaller `seq`. */
                before?: number;
                /** @description 1–1000, default 200. */
                limit?: number;
                /** @description Only these modules: comma-separated target prefixes, at most 8. */
                target?: string;
                /** @description Leave these modules out, as `target` (e.g. a noisy dependency). */
                skip_target?: string;
                /** @description Only rows from this time on (Unix seconds). */
                since?: number;
                /** @description Only rows before this time (Unix seconds). */
                until?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LogEntry"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    lookup_titles: {
        parameters: {
            query: {
                /** @description A name, or `tmdb:603`, `tvdb:81189`, `imdb:tt0133093`; 2–200 characters. */
                term: string;
                /** @description `movie` (Radarr) or `series` (Sonarr); both when left out. */
                kind?: string;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LookupOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    lookup_add: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["LookupAddIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LookupAddOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    lookup_cover: {
        parameters: {
            query: {
                /** @description The poster address a lookup named. */
                u: string;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/jpeg": unknown;
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    lookup_search: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["LookupSearchIn"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_servers: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["MediaServerOut"][];
                };
            };
        };
    };
    create_server: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["MediaServerIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["MediaServerOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_server: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["MediaServerIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["MediaServerOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_server: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_server: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["MediaServerTest"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_moments: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ListedMoment"][];
                };
            };
        };
    };
    get_moment: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["MomentPlace"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_moment: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_moment: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["MomentNote"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_channels: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ChannelOut"][];
                };
            };
        };
    };
    create_channel: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ChannelIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ChannelOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_channel: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ChannelIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ChannelOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_channel: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_channel: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NotifyTestResult"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_saved_nzbs: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"][];
                };
            };
        };
    };
    delete_many_nzbs: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbDeleteMany"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            /** @description Nothing chosen */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The default folder is among them; nothing was deleted */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_nzb_folders: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbFolder"][];
                };
            };
        };
    };
    create_nzb_folder: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbFolderCreate"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbFolder"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The parent folder is gone */
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description Four levels deep already, or too many folders */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_nzb_folder: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description This is the default folder */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    rename_nzb_folder: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbRename"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbFolder"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    set_nzb_folder_icon: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbFolderIcon"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbFolder"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    clear_nzb_folder_icon: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbFolder"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_nzb_folder_image: {
        parameters: {
            query?: {
                /** @description The version the URL names; such a URL is cached for good. */
                v?: string | null;
            };
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/png": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    set_nzb_folder_image: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbImageUpload"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbFolder"];
                };
            };
            /** @description Not a PNG, JPEG, GIF or WebP file */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            413: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    move_nzb_folder: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbFolderMove"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbFolder"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description Past four levels, inside itself, or the default folder */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    move_many_nzbs: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbMoveMany"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            /** @description Nothing chosen, or an NZB for the top */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description One of them, or the target, is gone */
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description Past four levels, inside itself, or the default folder */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    suggest_nzb_names: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbSuggestRequest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbSuggestPreview"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    apply_nzb_suggestions: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbSuggestApply"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbSuggestResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_saved_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    rename_saved_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbRename"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    check_saved_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            /** @description No Usenet provider is set up */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description Other checks are still running */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The providers could not be asked */
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    download_saved_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/x-nzb": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    move_saved_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbMove"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    keep_offline: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    remove_offline: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_nzb_poster: {
        parameters: {
            query?: {
                /** @description The version the URL names; such a URL is cached for good. */
                v?: string | null;
            };
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/webp": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    set_nzb_poster: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["NzbImageUpload"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            /** @description Not a PNG, JPEG, GIF or WebP file */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            413: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    clear_nzb_poster: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    replace_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ReplaceIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            /** @description The row is not a release of this entry's film or episode */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The entry, the search or the row is gone */
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description Incomplete on the providers, or saved as another entry */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The indexer did not deliver a usable NZB */
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    replacement_search: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SearchStarted"];
                };
            };
            /** @description The entry's name says no film or episode */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    replacements: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ReplacementsIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ReplacementCandidate"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    send_saved_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SendIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SendResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    stream_saved_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamInfo"];
                };
            };
            /** @description No usable Usenet provider is set up, and the entry has no copy on this server */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream limit is reached */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    set_entry_watched: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["WatchedIn"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_position: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                /** @description The stream's `resume_key` */
                key: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Position"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_position: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                /** @description The stream's `resume_key` */
                key: string;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PositionIn"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    inventory: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["InventoryIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Inventory"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_proxies: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProxyOut"][];
                };
            };
        };
    };
    create_proxy: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ProxyIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProxyOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_proxy: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ProxyTest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProxyTestResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_proxy: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ProxyIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProxyOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_proxy: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_actions: {
        parameters: {
            query?: {
                instance?: number;
                /** @description Comma-separated: proposed, approved, executing, done, failed, dismissed, expired. */
                state?: string;
                /** @description `import` or `remove`. */
                action?: string;
                /**
                 * @description Comma-separated reasons: better_download, failed, stalled, unimportable, not_upgrade,
                 *     pending_not_upgrade, arr_upgrade, episode_mismatch, episode_offset, manual_import,
                 *     manual_remove, no_progress.
                 */
                reason?: string;
                /**
                 * @description The id of the last action of the previous page: actions come latest change first, and the
                 *     page goes on after this one.
                 */
                before?: number;
                /**
                 * @description That action's `updated_at` as the previous page showed it (needs `before`). The page then
                 *     goes on from there even if the action changed or was removed since; without it a cursor
                 *     that changed since starts the list over.
                 */
                before_at?: number;
                /** @description 1–200, default 50. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ActionOut"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    approve_action: {
        parameters: {
            query?: {
                /**
                 * @description Only for an `episode_mismatch`: also remember how this series' names number its episodes, so
                 *     its next downloads with the same difference need no confirmation.
                 */
                remember?: boolean;
            };
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ActionOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    dismiss_action: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ActionOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    undismiss_action: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ActionOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_entries: {
        parameters: {
            query?: {
                instance?: number;
                /** @description Comma-separated: healthy, failed, stalled, import_wait. */
                class?: string;
                /**
                 * @description Only downloads that made no progress for the instance's warning time (`true`), or only
                 *     the others (`false`).
                 */
                no_progress?: boolean;
                /** @description Only downloads a person chose to leave alone (`true`), or only the others (`false`). */
                left?: boolean;
                /** @description Text in the release title, case-insensitive, at most 200 characters. */
                q?: string;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["EntryOut"][];
                };
            };
        };
    };
    decide_entry: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                instance: number;
                queue_id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["DecideBody"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ActionOut"] | null;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_episode_offsets: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["EpisodeOffsetOut"][];
                };
            };
        };
    };
    delete_episode_offset: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    pending: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PendingOut"];
                };
            };
        };
    };
    list_quality_claims: {
        parameters: {
            query?: {
                instance?: number;
                /** @description agrees, lower, higher or differs. */
                verdict?: string;
                /** @description Text in the release title, ≤ 200 characters. */
                q?: string;
                /** @description Seen within the last 1–365 days. */
                days?: number;
                /** @description Claims older than this id (paging). */
                before?: number;
                /** @description 1–500, default 100. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ClaimOut"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    quality_claims_summary: {
        parameters: {
            query?: {
                instance?: number;
                /** @description Claims seen within the last 1–365 days (default 90). */
                days?: number;
                /** @description Entries per list, 1–200 (default 50). */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ClaimSummaryOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    ready: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Ready"];
                };
            };
            503: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Ready"];
                };
            };
        };
    };
    get_retention: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Retention"];
                };
            };
        };
    };
    put_retention: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["Retention"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RetentionOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    manual_search: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SearchIn"];
            };
        };
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SearchStarted"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    manual_download: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                indexer: number;
                token: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description The .torrent or .nzb file */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/octet-stream": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    load_images: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["LoadImagesIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ImagesOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    image_state: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ImageStateIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ImagesOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    search_image: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description The picture */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/*": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    send_found_release: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SendSearchIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SendResult"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    search_status: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SearchStatus"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    search_cancel: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    search_releases: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ReleasesQuery"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SearchPage"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    search_stop: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SearchStatus"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    send_targets: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SendTargets"];
                };
            };
        };
    };
    list_series_ignores: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SeriesIgnoreOut"][];
                };
            };
        };
    };
    list_sessions: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SessionInfo"][];
                };
            };
        };
    };
    revoke_other_sessions: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RevokedSessions"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_session: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    stats: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["InstanceStats"][];
                };
            };
        };
    };
    compliance: {
        parameters: {
            query?: {
                /** @description Days to cover, ending today (UTC): 1–365, default 90. */
                days?: number;
                /** @description Only this instance; default all. */
                instance?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ComplianceOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    forecast: {
        parameters: {
            query?: {
                /** @description Only this instance; default all. */
                instance?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ForecastOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    history: {
        parameters: {
            query?: {
                /** @description Days to cover, ending today (UTC): 1–365, default 30. */
                days?: number;
                /**
                 * @description Hours to cover instead of days, ending with the current hour (UTC): 1–168. Each entry
                 *     of the answer is then one hour.
                 */
                hours?: number;
                /** @description Only this instance; default all. */
                instance?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["HistoryOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    outcomes: {
        parameters: {
            query?: {
                /** @description Days to cover, ending now: 1–365, default 30. */
                days?: number;
                /** @description Only this instance; default all. */
                instance?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["OutcomesOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    start_stream: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["StartIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamInfo"];
                };
            };
            /** @description Not a Usenet release, or no usable Usenet provider is set up */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The release link expired */
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream limit is reached */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    start_own_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["StartNzbIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamInfo"];
                };
            };
            /** @description Neither or both of text and address, an address that may not be fetched, or no Usenet provider */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The text is larger than 16 MiB */
            413: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream limit is reached */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_stream: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamInfo"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    stop_stream: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    another_copy: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["AnotherIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["AnotherOut"];
                };
            };
            /** @description The release's name says no film or episode */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream or the search is gone, or no other copy could be used */
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream limit is reached */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    browse_files: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamInfo"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The release has not been read yet, or a file is being opened */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The user has another stream running */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    create_cast: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["CastIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["CastLink"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    detach_stream: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    download_video: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/octet-stream": unknown;
                };
            };
            206: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/octet-stream": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream is not ready yet */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The range lies outside the file */
            416: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            /** @description The stream already has as many downloads as it allows */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_files: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamFiles"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    download_file: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                n: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/octet-stream": unknown;
                };
            };
            206: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/octet-stream": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The release has not been read yet */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The range lies outside the file */
            416: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            /** @description The stream already has as many downloads as it allows */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    file_epub: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                n: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["EpubInfo"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            415: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    file_epub_chapter: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                n: number;
                c: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["EpubChapter"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            415: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    file_epub_resource: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                n: number;
                r: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/*": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            415: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    file_image: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                n: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "image/*": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            413: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            415: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    play_file: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                n: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamInfo"];
                };
            };
            /** @description The file is not a video the player opens */
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream is not showing its files */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    media_playlist: {
        parameters: {
            query?: {
                /** @description Index into the session's audio list; absent = video only. */
                audio?: number | null;
            };
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/vnd.apple.mpegurl": unknown;
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    init_segment: {
        parameters: {
            query?: {
                /** @description Index into the session's audio list; absent = video only. */
                audio?: number | null;
            };
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "video/mp4": unknown;
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    master_playlist: {
        parameters: {
            query?: {
                /** @description Index into the session's audio list; absent = video only. */
                audio?: number | null;
            };
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/vnd.apple.mpegurl": unknown;
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    stream_moments: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Moment"][];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description No video is ready to play */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    add_moment: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["MomentIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Moment"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description No video is ready, its release is not saved, or the list is full */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    unlock_stream: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["StreamPassword"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamInfo"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The stream is not waiting for a password */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description Too many tries, or the user has another stream running */
            429: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    image_subtitles: {
        parameters: {
            query: {
                /** @description A time in the film, in milliseconds; the answer covers the segment that holds it. */
                at: number;
            };
            header?: never;
            path: {
                id: string;
                k: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PictureSegmentOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    seek_preview: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                /** @description `<n>.m4s` */
                file: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "video/mp4": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            502: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    save_nzb: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description This NZB was already saved */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["NzbEntry"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            /** @description The NZB has not arrived yet, or the library is full */
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    saved: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SavedSubtitles"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    forget: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                sid: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    media_segment: {
        parameters: {
            query?: {
                /** @description Index into the session's audio list; absent = video only. */
                audio?: number | null;
            };
            header?: never;
            path: {
                id: string;
                /** @description `<n>.m4s` */
                file: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "video/mp4": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    subtitles: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
                /** @description `<k>.m3u8` or `<k>-<n>.vtt` */
                file: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    upload: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["UploadIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SubtitleFile"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            413: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    stuck: {
        parameters: {
            query?: {
                /** @description Only this instance; default all. */
                instance?: number;
                /** @description List the titles stuck for this cause (a `cause` of the answer). Without it only the counts. */
                cause?: string;
                /** @description Only titles that contain this text (at most 200 characters). */
                q?: string;
                /** @description Titles to skip, from `next_offset`. */
                offset?: number;
                /** @description Titles per page: 1–200, default 50. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StuckOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    certificate: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["DeviceCertificate"];
                };
            };
        };
    };
    certificate_download: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            /** @description The certificate, DER */
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/x-x509-ca-cert": unknown;
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    run_integrity: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    run_job: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: string;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    problems: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Problem"][];
                };
            };
        };
    };
    status: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SystemStatus"];
                };
            };
        };
    };
    storage: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Storage"];
                };
            };
        };
    };
    list_targets: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TargetOut"][];
                };
            };
        };
    };
    create_target: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["TargetDef"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TargetOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    export_targets: {
        parameters: {
            query?: {
                /** @description Comma-separated target ids. Absent: every target. */
                ids?: string | null;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PresetFile"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    import_targets: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PresetFile"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ImportOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    preview_target: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["PreviewRequest"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["PreviewOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_target: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TargetOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_target: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["TargetDef"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TargetOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_target: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_titles: {
        parameters: {
            query?: {
                instance_id?: number | null;
                /** @description Matches the title or any alias. */
                q?: string | null;
                /** @description `resolved`, `gap` or `ambiguous` (shares a title with another item of its instance). */
                status?: string | null;
                limit?: number | null;
                offset?: number | null;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TitleList"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    title_languages: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["LanguageOut"][];
                };
            };
        };
    };
    match_release: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["MatchIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["MatchOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    refresh_titles: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["RefreshIn"];
            };
        };
        responses: {
            202: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    title_renames: {
        parameters: {
            query?: {
                instance_id?: number;
                /** @description Only renames of this title (`media_id`). */
                media_id?: number;
                /** @description `true`: only renames that were made; `false`: only the ones `log` mode would make. */
                applied?: boolean;
                /** @description Only renames whose original or new name holds this text (1–200 characters). */
                q?: string;
                /** @description Only renames older than this id: pass the last row's `id`. */
                before?: number;
                /** @description 1–500, default 200. */
                limit?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["RenameOut"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    title_sources: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SourcesOut"];
                };
            };
        };
    };
    title_stats: {
        parameters: {
            query?: {
                instance_id?: number | null;
                /** @description 1 – 365, default 30. */
                days?: number | null;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StatDay"][];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    title_yield: {
        parameters: {
            query?: {
                instance_id?: number | null;
                /** @description 1 – 90, default 30. */
                days?: number | null;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TitleYield"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    put_title_yield_settings: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["TitleYieldSettings"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TitleYieldSettings"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_title: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TitleDetail"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    add_alias: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["AliasIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TitleDetail"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    remove_alias: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
                alias_id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TitleDetail"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    guide: {
        parameters: {
            query?: {
                /** @description Measured throughput of one connection in MB/s (0.1–50); default 0.75. */
                mbps?: number;
            };
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["Guide"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_providers: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProviderOut"][];
                };
            };
        };
    };
    create_provider: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ProviderIn"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProviderOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_provider: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_provider: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["ProviderPatch"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProviderOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    set_quota: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["QuotaIn"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ProviderOut"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    test_provider: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["TestOut"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    get_settings: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamSettings"];
                };
            };
        };
    };
    patch_settings: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["StreamSettingsPatch"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["StreamSettings"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    usenet_status: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["UsenetStatus"];
                };
            };
        };
    };
    list_users: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["UserInfo"][];
                };
            };
        };
    };
    create_user: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["CreateUser"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["UserInfo"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_user: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_user: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["UpdateUser"];
            };
        };
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    reset_user_passkeys: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    reset_user_two_factor: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    list_views: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SavedView"][];
                };
            };
        };
    };
    create_view: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SaveView"];
            };
        };
        responses: {
            201: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SavedView"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    update_view: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody: {
            content: {
                "application/json": components["schemas"]["SaveView"];
            };
        };
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["SavedView"];
                };
            };
            400: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
            409: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    delete_view: {
        parameters: {
            query?: never;
            header?: never;
            path: {
                id: number;
            };
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            204: {
                headers: {
                    [name: string]: unknown;
                };
                content?: never;
            };
            404: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ErrorBody"];
                };
            };
        };
    };
    continue_watching: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["ContinueItem"][];
                };
            };
        };
    };
    library_progress: {
        parameters: {
            query?: never;
            header?: never;
            path?: never;
            cookie?: never;
        };
        requestBody?: never;
        responses: {
            200: {
                headers: {
                    [name: string]: unknown;
                };
                content: {
                    "application/json": components["schemas"]["EntryProgress"][];
                };
            };
        };
    };
}
