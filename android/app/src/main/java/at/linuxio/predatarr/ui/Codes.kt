package at.linuxio.predatarr.ui

// What the codes of the server mean, in the words of the web interface (web/src/lib/format.ts and beside it).

val STATUS = mapOf(
    "ok" to "Meets target",
    "violation" to "Below target",
    "missing" to "No file",
    "unknown" to "Can't tell",
    "excluded" to "Skipped",
    "ignored" to "Ignored",
)

val KIND = mapOf(
    "audio" to "Audio",
    "subtitle" to "Subtitles",
    "quality" to "Quality",
    "missing" to "No file",
)

/** How far the hunt for an item is. */
val HUNT_STATE = mapOf(
    "idle" to "Idle",
    "queued" to "Queued",
    "dispatched" to "Search sent",
    "searched" to "Searched",
    "grabbed" to "Grabbed",
    "imported" to "Imported",
    "resolved" to "Resolved",
    "cooldown" to "Cooldown",
    "stalled" to "Stalled",
    "exhausted" to "Given up",
    "looping" to "Upgrade loop",
)

/** How far one command to an instance is. */
val HUNT_RECORD = mapOf(
    "dispatching" to "Sending",
    "dispatched" to "Running",
    "completed" to "Completed",
    "failed" to "Failed",
    "aborted" to "Aborted",
    "dispatch_failed" to "Not sent",
    "dispatch_unknown" to "Send unconfirmed",
)

val COMMAND = mapOf(
    "MoviesSearch" to "Movie search",
    "EpisodeSearch" to "Episode search",
    "BazarrSearch" to "Subtitle search (Bazarr)",
    "ReleaseCheck" to "Release check", "ReleaseGrab" to "Release taken from a check",
    "SeasonSearch" to "Season search",
    "RescanMovie" to "Rescan movie",
    "RescanSeries" to "Rescan series",
)

/** Why predatarr proposes or did something with a download. */
val QUEUE_REASON = mapOf(
    "better_download" to "Import a better download",
    "arr_upgrade" to "Import the *arr's own upgrade it matched by id only",
    "episode_mismatch" to "Import despite its episode number",
    "episode_offset" to "Import by a numbering you confirmed",
    "failed" to "Remove a failed download",
    "stalled" to "Remove a stalled download",
    "unimportable" to "Remove a download that can't be imported",
    "not_upgrade" to "Remove a download the *arr calls no upgrade",
    "pending_not_upgrade" to "Remove a download that would be no upgrade",
    "no_progress" to "Remove a download that made no progress",
    "manual_import" to "Import a download anyway (you chose it)",
    "manual_remove" to "Remove a download (you chose it)",
)

val QUEUE_BLOCK = mapOf(
    "not_upgrade" to "The *arr says it is no upgrade",
    "matched_by_id" to "Matched by id only: the *arr wants a manual import",
    "other" to "The *arr can't import it",
)

val QUEUE_STATE = mapOf(
    "proposed" to "To review",
    "approved" to "Approved",
    "executing" to "Running",
    "done" to "Done",
    "failed" to "Failed",
    "dismissed" to "Dismissed",
    "expired" to "No longer applies",
)

val QUEUE_CLASS = mapOf(
    "healthy" to "Downloading",
    "failed" to "Failed",
    "stalled" to "Stalled",
    "import_wait" to "Waiting for import",
)

/** What predatarr noted about a download, and why a file of it is not taken. */
val QUEUE_NOTE = mapOf(
    "waiting" to "Giving the *arr time to import it",
    "no_download_id" to "The *arr gave no download id",
    "no_files" to "No importable files found",
    "listing_failed" to "Could not list the files",
    "rejected_by_arr" to "The *arr rejected it for a reason predatarr won't override",
    "episode_mismatch" to "Its name gives another episode number",
    "outside_download" to "File is outside the download folder",
    "other_download" to "File belongs to another download",
    "not_matched" to "Not matched to what the *arr downloaded",
    "name_mismatch" to "Matched by id only, and its name is none of the series' or movie's titles: check it by hand, or add the name as a language title",
    "item_unknown" to "Not in the synced library yet",
    "item_unreadable" to "Stored file data is unreadable",
    "no_target" to "The item has no target",
    "current_meets_target" to "The current file already meets the target",
    "current_unverified" to "The current file has no media info to compare",
    "loses_language" to "Would lose a wanted language",
    "lower_quality" to "Would lower the quality",
    "quality_not_allowed" to "Quality not allowed by the profile",
    "lower_custom_format_score" to "Lower custom format score",
    "known_violation" to "Breaks the target",
    "language_unverified" to "Languages can't be verified",
    "no_improvement" to "Not better than the current file",
    "arr_would_upgrade" to "Not better for the target, but the *arr counts it as an upgrade: import or remove it by hand",
    "import_off" to "Better, but importing better downloads is switched off",
    "dismissed" to "You dismissed predatarr's proposal for it",
)

val QUEUE_RESULT = mapOf(
    "no_longer_better" to "The download no longer beats the current file",
    "no_longer_applies" to "No longer applies",
    "no_longer_unimportable" to "It became importable",
    "gone_from_queue" to "It left the queue",
    "dismissal_undone" to "You took the dismissal back",
    "nothing_to_import" to "No file of it could be imported",
    "no_download_id" to "The *arr gave no download id",
    "instance_unreachable" to "Could not reach the instance",
    "instance_error" to "The instance answered with an error",
    "import_too_slow" to "The *arr did not finish the import within six hours",
    "instance_invalid_response" to "The import did not change the library",
    "instance_auth_failed" to "The instance rejected the API key",
    "internal" to "Internal error",
    "instance_redirected" to "The instance answered with a redirect",
    "instance_response_too_large" to "The instance sent a response that is too large",
    "unsupported_version" to "The instance's version is not supported",
    "request_forbidden" to "The instance refused the request",
)

val QUEUE_IMPROVE = mapOf(
    "fills_missing" to "fills a missing file",
    "audio_language" to "has the wanted audio language",
    "subtitles" to "has the wanted subtitles",
    "preferred_alternative" to "reaches an alternative the hunt keeps searching for",
    "quality" to "has higher quality",
)

/** Why no hunt can fix an item at the moment. */
val BLOCKED = mapOf(
    "upgrades_disabled" to "Upgrades disabled in the profile",
    "profile_ignores_language" to "Profile does not score the language",
    "cutoff_below_target" to "Profile cutoff below the target",
    "extras_not_imported" to "Extra files are not imported",
    "media_info_off" to "The *arr does not analyse video files",
    "propers_preferred" to "The *arr keeps PROPER and REPACK files",
    "file_revision" to "The file is a PROPER or REPACK",
    "profile_language_rejects" to "Profile language rejects the wanted one",
    "no_dub" to "No release in the wanted language exists",
    "dub_refused_quality" to "Wanted language exists, but the profile does not allow its quality",
    "dub_refused_score" to "Wanted language exists, but its format score is below the profile's minimum",
    "dub_refused_upgrade" to "Wanted language exists, but the profile does not count it as an upgrade",
)

val WARNING = mapOf(
    "no_dub" to "No release in the wanted language exists; hunted anyway",
    "extras_not_imported" to "External subtitles are invisible: turn on \"Import Extra Files\" in Media Management and list your subtitle extensions (e.g. srt).",
    "media_info_missing" to "The file has no media info yet; a rescan in the *arr may fill it in.",
    "media_info_off" to "The *arr does not analyse video files, so no file gets media info and a rescan cannot help: turn on \"Analyse video files\" in Media Management (Show Advanced), then rescan the library.",
    "propers_preferred" to "While \"Propers and Repacks\" is preferred, the *arr never replaces a PROPER or REPACK with a first release of the same quality, whatever its language or score. Set it to \"Do not Prefer\" in Media Management to let language upgrades through.",
    "file_revision" to "The file is a PROPER or REPACK, and the *arr replaces one only with a release marked the same or of a better quality: a first release in the wanted language is refused. Set \"Propers and Repacks\" to \"Do not Prefer\" in its Media Management to let it through.",
    "subtitles_unclear" to "Only unclear subtitle data decides this: a subtitle track without a language label, or external files not read yet. The target's Unclear subtitles setting says how it counts.",
    "dub_refused_quality" to "Wanted language exists, but the profile does not allow its quality; hunted anyway",
    "dub_refused_score" to "Wanted language exists, but its format score is below the profile's minimum; hunted anyway",
    "dub_refused_upgrade" to "Wanted language exists, but the profile does not count it as an upgrade; hunted anyway",
)

val SYNC_ERROR = mapOf(
    "instance_unreachable" to "Could not reach the instance.",
    "instance_auth_failed" to "The instance rejected the API key.",
    "instance_redirected" to "The instance answered with a redirect. Use the final URL.",
    "instance_error" to "The instance answered with an error.",
    "instance_response_too_large" to "The instance sent a response that is too large.",
    "instance_invalid_response" to "The instance sent a response predatarr does not understand.",
    "unsupported_version" to "Not the app chosen as its kind, or a version Predatarr does not support (needed: Radarr 5, Sonarr 4 or newer; Whisparr 2 and 3 are two kinds).",
    "api_key_unreadable" to "The stored API key cannot be decrypted. Enter it again.",
    "invalid_base_url" to "The stored URL is invalid. Edit the instance.",
    "internal" to "An internal error stopped this. See the Logs page.",
)

val PHASE = mapOf(
    "connecting" to "Connecting",
    "metadata" to "Reading profiles and tags",
    "movies" to "Fetching movies",
    "series" to "Fetching series",
    "episodes" to "Fetching episodes",
    "subtitles" to "Fetching subtitle files",
    "saving" to "Saving",
)

val HUNT_NOTE = mapOf(
    "bazarr_unreachable" to "Bazarr could not be reached. Ask again once it is back.",
    "bazarr_unknown_item" to "Bazarr does not know this item yet.",
    "bazarr_profile_mismatch" to "Bazarr's language profile for this item has none of the wanted subtitle languages.",
    "bazarr_no_subtitle" to "Bazarr found no subtitle.",
    "bazarr_not_visible" to "Bazarr downloaded a subtitle, but the *arr does not list it. For Radarr, turn on Import Extra Files in Media Management.",
    "bazarr_auth_failed" to "Bazarr rejected the API key.",
    "bazarr_redirected" to "Bazarr answered with a redirect. Use the final URL.",
    "bazarr_error" to "Bazarr answered with an error.",
    "bazarr_response_too_large" to "Bazarr sent a response that is too large.",
    "bazarr_invalid_response" to "Bazarr sent a response predatarr does not understand.",
)

val DISCOVERY_STATE = mapOf(
    "pending" to "Pending",
    "filtered_out" to "Filtered out",
    "unmapped" to "Not mapped yet",
    "expired" to "Gave up mapping",
    "skipped" to "Nothing to do",
    "proposed" to "To review",
    "approved" to "Approved",
    "adding" to "Adding…",
    "added" to "Added",
    "season_monitored" to "Season monitored",
    "rejected" to "Rejected",
    "failed" to "Failed",
)

val DISCOVERY_REASON = mapOf(
    "adult" to "Adult content",
    "format" to "Format not selected",
    "country" to "Country not selected",
    "title_exclude" to "Title excluded",
    "genres" to "Genre filter",
    "tags" to "Tag filter",
    "sources" to "Source material filter",
    "popularity" to "Below minimum popularity",
    "episodes" to "Too few episodes",
    "sequel" to "Sequels are skipped",
    "sequel_not_in_library" to "Sequel of a show not in Sonarr",
    "language" to "Language not selected",
    "radarr_unavailable" to "Radarr was unreachable",
    "excluded_in_radarr" to "Excluded in Radarr's list exclusions",
    "unmonitored_in_radarr" to "Movie is unmonitored in Radarr",
    "already_in_radarr" to "Already in Radarr",
    "tmdb_not_found" to "Radarr's lookup doesn't know this TMDB id",
    "movie_exists" to "Already added in Radarr; reset to re-plan",
    "radarr_rejected" to "Radarr rejected the change",
    "no_rules" to "No discovery rule",
    "sonarr_unavailable" to "Sonarr was unreachable",
    "excluded_in_sonarr" to "Excluded in Sonarr's import list exclusions",
    "unmonitored_in_sonarr" to "Series is unmonitored in Sonarr",
    "already_monitored" to "Already monitored in Sonarr",
    "conflict" to "Sources disagree on the TVDB series or TMDB movie: pick one",
    "cap_reached" to "Automatic add cap reached; review by hand",
    "add_unknown" to "The *arr didn't confirm the add; check it, then retry",
    "root_folder_missing" to "The rule's root folder no longer exists in the *arr",
    "quality_profile_missing" to "The rule's quality profile no longer exists in the *arr",
    "tvdb_not_found" to "Sonarr's lookup doesn't know this TVDB id",
    "series_exists" to "Already added in Sonarr; reset to re-plan",
    "rule_deleted" to "Its rule was deleted",
    "unmapped" to "No TVDB or TMDB mapping",
    "sonarr_rejected" to "Sonarr rejected the change",
    "instance_unreachable" to "Could not reach the instance",
    "instance_error" to "The instance answered with an error",
    "instance_auth_failed" to "The instance rejected the API key",
    "instance_redirected" to "The instance answered with a redirect; use the final URL",
    "instance_response_too_large" to "The instance sent a response that is too large",
    "instance_invalid_response" to "The instance sent a response predatarr does not understand",
    "unsupported_version" to "Unsupported version (Radarr 5+ or Sonarr 4+ required)",
    "request_forbidden" to "The instance refused the request",
    "season_missing" to "Sonarr has no such season",
    "series_changed" to "The series changed in Sonarr; retry",
    "unexpected_diff" to "Sonarr changed more than expected; check it",
    "options_missing" to "Internal error; retry",
    "storage_failed" to "Internal error; retry",
    "wrong_plan" to "Internal error; retry",
)

val FORMAT = mapOf(
    "TV" to "TV",
    "TV_SHORT" to "TV short",
    "ONA" to "ONA",
    "OVA" to "OVA",
    "SPECIAL" to "Special",
    "MOVIE" to "Movie",
    "MUSIC" to "Music",
    "OTHER" to "Other",
)

val PROBLEM = mapOf(
    "instance_paused" to "is paused",
    "instance_sync_failed" to "could not sync its library",
    "indexer_failing" to "is failing",
    "indexer_disabled" to "refused the credentials and is waiting to retry",
    "indexer_limited" to "has used up its searches",
    "download_client_held" to "waits for its download client",
    "unclean_stop" to "predatarr restarted after it ended unexpectedly",
    "usenet_provider_paused" to "is paused after repeated failures",
    "disk_low" to "Free disk space on the data volume is low",
    "integrity_failed" to "The database check found damage",
    "backup_failed" to "The last scheduled snapshot failed",
    "arr_health_gate" to "holds automatic searches back (its health list)",
    "library_held" to "was not updated: the last sync looked wrong",
    "certificate_expiring" to "The TLS certificate needs renewing",
    "account_expiring" to "nears the end date of its paid account",
)

val INDEXER_ERROR = mapOf(
    "indexer_unreachable" to "predatarr could not reach the indexer.",
    "indexer_rate_limited" to "The indexer refused the request: too many in a short time, or its limit is reached.",
    "query_limit_reached" to "The request limit set here for the indexer was spent, so it was not asked.",
    "indexer_auth_failed" to "The indexer refused the API key. It is tried again later; if it stays refused, replace the key and test it.",
    "indexer_error" to "The indexer answered with an error.",
    "indexer_response_too_large" to "The indexer's answer was too large.",
    "indexer_invalid_response" to "The answer was not a Newznab/Torznab document.",
    "indexer_link_refused" to "predatarr refused the indexer's download link; the log says why.",
)

/** The reason of a problem, per kind; one that is not known is shown as it is. */
val PROBLEM_WHY = mapOf(
    "instance_paused" to mapOf(
        "auth_failed" to "The instance rejected the API key.",
        "user" to "Paused by hand.",
    ),
    "instance_sync_failed" to SYNC_ERROR,
    "indexer_failing" to INDEXER_ERROR,
    "indexer_disabled" to INDEXER_ERROR,
    "indexer_limited" to mapOf(
        "limit_reached" to "Searches get only cached answers until midnight UTC.",
        "learned_limit_reached" to "The limit was learned from the indexer's answers. Searches get only cached answers until midnight UTC.",
        "window_limit_reached" to "Searches get only cached answers until its limit has room again.",
    ),
    "download_client_held" to mapOf(
        "paused" to "The client is paused: downloads wait, and so do automatic searches.",
        "disk_full" to "The client is out of disk space: downloads wait, and so do automatic searches.",
    ),
    "unclean_stop" to mapOf(
        "panic" to "It crashed. The status under Settings, System has the message.",
        "failed" to "It gave up with an error. The status under Settings, System has it.",
        "lost" to "It was killed, ran out of memory or lost power.",
    ),
    "usenet_provider_paused" to mapOf(
        "open" to "Not answering; it is tried again soon.",
        "half_open" to "Being tried again.",
    ),
    "backup_failed" to mapOf(
        "disk_full" to "The disk is full.",
        "failed" to "The log says why.",
    ),
    "certificate_expiring" to mapOf(
        "expiring" to "It ends within 14 days.",
        "expired" to "It has expired.",
    ),
    "account_expiring" to mapOf(
        "expiring" to "The date you entered is within 14 days. Renew the account, or change the date.",
        "expired" to "The date you entered has passed. Renew the account, or change the date.",
    ),
    "library_held" to mapOf(
        "files" to "Many files were reported missing at once.",
        "items" to "Far fewer items were returned than are stored.",
    ),
    "arr_health_gate" to mapOf(
        "indexers" to "It reports that no indexer can search.",
        "download_client" to "It reports that no download client works.",
        "import" to "It reports that it cannot import.",
    ),
)

/** Why the release filter, or a check of a download, refuses a release. */
val RULES = mapOf(
    "quality_not_allowed" to "Quality not allowed",
    "below_min_format_score" to "Custom format score too low",
    "not_an_upgrade" to "No upgrade of the file",
    "size_limit" to "Size outside the limits",
    "release_profile" to "Refused by a release profile",
    "other_title" to "Names another title than the one searched by id",
    "other_film" to "Another film: its year or season does not fit",
    "bonus_disc" to "A disc of extras, not the film",
    "blocked_group" to "Group left out for the title after an upgrade loop",
    "imported_without_fix" to "Already imported without fixing the item",
    "removed_no_upgrade" to "Its download was removed as no upgrade",
    "removed_no_files" to "Its download held no file to import",
)
