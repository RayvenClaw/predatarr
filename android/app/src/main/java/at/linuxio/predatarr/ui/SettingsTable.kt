package at.linuxio.predatarr.ui

// What can be set for an instance: the words and the limits of the web interface, web/src/pages/instances/settingsSpec.ts.
// The server checks every value again. A test holds the names against openapi.json.

internal enum class Kind { SPAN, WHOLE, SHARE, SWITCH, LANGUAGES, ONE, CLOCK, DAYS, ZONE, OFFSET }

/** One setting. [more] is fine tuning, which is not shown at first; [only] the kinds of instance it does something on, for [fits]. */
internal class Setting(
    val key: String, val kind: Kind, val label: String, val hint: String = "", val least: Double = 0.0, val most: Double = 0.0,
    /** 0 is let through beside the limits, as it turns the setting off. */
    val zero: Boolean = false, val options: List<Pair<String, String>> = emptyList(), val only: String? = null, val more: Boolean = false,
)

internal class SettingGroup(val section: String, val title: String, val text: String, val all: List<Setting>, val only: String? = null)

/** A part of what Predatarr does for an instance. One with a [key] can be switched off as a whole. */
internal class Section(val id: String, val title: String, val text: String, val key: String? = null, val label: String = "", val on: String = "true", val off: String = "false", val without: String = "", val only: String? = null)

private const val HOUR = 3600.0
private const val DAY = 86400.0

internal val sections = listOf(
    Section("sync", "Library sync", "How Predatarr reads the library. Always on: everything else builds on it."),
    Section("hunting", "Hunting", "Searches the *arr for missing items and upgrades, when, and how often to retry.", "hunting_enabled", "Hunt for missing items and upgrades", "true", "false", "Hunting is off: no searches, rescans or subtitle downloads are sent for this instance, not even manual ones. Syncing and the download queue carry on."),
    Section("queue", "Download manager", "Imports better finished downloads and clears out stuck or useless ones.", "queue_mode", "Manage the download queue", "propose", "off", "The download manager is off: Predatarr does not touch this instance's queue."),
    Section("titles", "Language titles", "Finds and renames releases named by a title in another language.", "titles_enabled", "Use language titles", "true", "false", "Language titles are off: searches and release names are left alone.", only = "main"),
    Section("filter", "Release filter", "Drops releases this instance would reject anyway before the proxy answers.", "filter_mode", "Filter releases", "log", "off", "The release filter is off: the proxy passes every release on.", only = "main"),
    Section("formats", "Language formats", "Adds a custom format for each language your targets want to the *arr, and scores it in the profiles that need it.", "formats_mode", "Manage language formats", "propose", "off", "Language formats are off: Predatarr changes nothing more in the *arr's profiles. What it already wrote stays there; its checks page removes it, and shows what Predatarr would do.", only = "main"),
    Section("delay", "Delay for the wanted language", "Makes the *arr wait before grabbing an English release for items that want another language; a release that scores that language goes at once.", "delay_mode", "Manage the delay profile", "propose", "off", "The delay profile is off: Predatarr changes nothing more in the *arr's delay profiles. What it already wrote stays there; its checks page takes it back.", only = "main"),
)

private val deciders = listOf("inherit" to "Like Mode", "propose" to "Propose (you approve)", "auto" to "Automatic")

internal val settingGroups = listOf(
    SettingGroup("sync", "Sync", "How often Predatarr reads the library.", listOf(
        Setting("full_sync_interval", Kind.SPAN, "Full sync every", "1 hour – 7 days", least = HOUR, most = 7 * DAY),
        Setting("monitored_only", Kind.SWITCH, "Only monitored items", "Unmonitored items are skipped."),
        Setting("skip_unreleased", Kind.SWITCH, "Skip unreleased items", "Items not yet available are skipped."),
        Setting("http_concurrency", Kind.WHOLE, "Parallel requests to the *arr", "1 – 16", least = 1.0, most = 16.0, more = true),
    )),
    SettingGroup("hunting", "Searches", "How many searches Predatarr asks the *arr for, and in what order.", listOf(
        Setting("cycle_interval", Kind.SPAN, "Hunt cycle every", "5 minutes – 24 hours", least = 300.0, most = DAY),
        Setting("batch_missing", Kind.WHOLE, "Missing items per cycle", "0 – 100 (0 disables)", least = 0.0, most = 100.0, more = true),
        Setting("batch_upgrade", Kind.WHOLE, "Upgrades per cycle", "0 – 100 (0 disables)", least = 0.0, most = 100.0, more = true),
        Setting("hourly_search_cap", Kind.WHOLE, "Searches per hour", "1 – 1,000", least = 1.0, most = 1000.0),
        Setting("daily_search_cap", Kind.WHOLE, "Searches per day", "1 – 10,000", least = 1.0, most = 10000.0),
        Setting("daily_upgrade_cap", Kind.WHOLE, "Upgrades per day", "1 – 10,000 real upgrades per 24 h: releases the cycle's searches brought in for items that have a file, imported or still downloading. Searches that download nothing don't count, nor do missing items and manual hunts.", least = 1.0, most = 10000.0),
        Setting("max_queue", Kind.WHOLE, "Pause hunting at this many queued items", "0 – 1,000; 0 never pauses", least = 0.0, most = 1000.0, more = true),
        Setting("max_queue_gb", Kind.WHOLE, "Pause hunting at this much left to download (GiB)", "0 – 100,000 GiB; 0 never pauses. Counts the bytes still to download in the queue, where the setting above counts entries. Downloads you left alone on Downloads don't count.", least = 0.0, most = 100000.0, more = true),
        Setting("health_gate", Kind.SWITCH, "Pause while the *arr says it cannot search", "Its health check “No indexers available with Automatic Search” holds automatic searches back; your own hunts still go out.", more = true),
        Setting("download_client_gate", Kind.SWITCH, "Pause while no download client works", "Its health checks “No download client is available” and “All download clients are unavailable” hold automatic searches back, so no attempt is spent on a grab that has nowhere to go; your own hunts still go out.", more = true),
        Setting("import_gate", Kind.SWITCH, "Pause while the *arr cannot import", "A missing root folder or mount, a wrong remote path mapping or import handling off hold automatic searches back. Off by default: one missing folder of several would stop all hunting.", more = true),
        Setting("client_gate", Kind.SWITCH, "Pause while the download client is paused or full", "Needs a download client linked under Connections.", more = true),
        Setting("order", Kind.ONE, "Search order", "Which items a cycle picks first.", options = listOf("least_recently_searched" to "Least recently searched", "random" to "Random", "newest" to "Newest first", "oldest" to "Oldest first"), more = true),
        Setting("series_stragglers_first", Kind.SWITCH, "Fix the rest of mostly done series first", "When most of a series already meets its target, its remaining episodes are searched before upgrades of other series.", only = "seasons", more = true),
        Setting("hunt_by_chance", Kind.SWITCH, "Hunt by chance of success", "Upgrades go in the order past searches worked: first of the season, then the series, then titles with the same target and original language. Starts once 200 searches and 5 fixes are on record.", more = true),
        Setting("long_shot_share", Kind.WHOLE, "Share for long shots (%)", "0 – 100 percent of a day's searches, at least 24 a day, for upgrades less than half as likely as the average. 0 never searches them, 100 sets no limit.", least = 0.0, most = 100.0, more = true),
        Setting("use_release_checks", Kind.SWITCH, "Let release checks steer hunts", "Skip items where a check found nothing the *arr could use, and search items with a downloadable fix first. Checks are made from an item's details.", more = true),
        Setting("release_check_valid_for", Kind.SPAN, "A release check stays valid for", "1 hour – 30 days", least = HOUR, most = 30 * DAY, more = true),
        Setting("hunt_missing", Kind.SWITCH, "Hunt missing files"),
        Setting("hunt_quality", Kind.SWITCH, "Hunt quality upgrades"),
        Setting("hunt_audio", Kind.SWITCH, "Hunt audio language", only = "video"),
        Setting("subtitle_fix", Kind.ONE, "Subtitle-only findings", "Searching re-downloads the whole file, so it is opt-in. Bazarr fetches just the subtitle: connect it under Connections first.", options = listOf("report" to "Report only", "search" to "Search for a new release", "bazarr" to "Download the subtitle with Bazarr"), only = "video"),
        Setting("bazarr_batch", Kind.WHOLE, "Bazarr requests per cycle", "0 – 50 (0 disables)", least = 0.0, most = 50.0, more = true, only = "main"),
        Setting("bazarr_daily_cap", Kind.WHOLE, "Bazarr requests per day", "1 – 1,000. Subtitle providers limit downloads per day.", least = 1.0, most = 1000.0, more = true, only = "main"),
        Setting("bazarr_wait", Kind.SPAN, "Wait for Bazarr up to", "1 minute – 1 hour per request before giving up", least = 60.0, most = HOUR, more = true, only = "main"),
    )),
    SettingGroup("hunting", "Schedule", "Keep hunting out of busy hours, or restrict it to a night window. Outside the window Predatarr still syncs and tracks searches that are running, but sends no new automatic searches or rescans; a hunt you start yourself still goes out (the search caps apply).", listOf(
        Setting("window_mode", Kind.ONE, "Hunting window", options = listOf("always" to "Hunt at any time", "only_within" to "Hunt only inside the window", "never_within" to "Quiet hours: never hunt inside the window")),
        Setting("window_start", Kind.CLOCK, "Window starts", "Local time"),
        Setting("window_end", Kind.CLOCK, "Window ends", "An earlier time than the start means after midnight"),
        Setting("window_days", Kind.DAYS, "Days", "The day the window starts on"),
        Setting("window_time_zone", Kind.ZONE, "Your time zone", "Type a city or region. The window follows its daylight saving time."),
        Setting("window_utc_offset", Kind.OFFSET, "Fixed UTC offset", "Used without a time zone, e.g. +02:00 or -05:00. The same all year."),
    )),
    SettingGroup("hunting", "Retries", "What happens after a search.", listOf(
        Setting("item_cooldown", Kind.SPAN, "Wait after a search", "1 hour – 365 days", least = HOUR, most = 365 * DAY, more = true),
        Setting("cooldown_growth", Kind.SWITCH, "Wait longer after each search that finds nothing", "Each search in a row without a grab doubles the next wait, up to the longest wait below. A grab, an import, a changed file or target, your own hunt or a new release of the title starts over.", more = true),
        Setting("cooldown_max", Kind.SPAN, "Longest wait", "1 – 365 days", least = DAY, most = 365 * DAY, more = true),
        Setting("release_timing", Kind.SWITCH, "Search again when something comes out", "An episode's air date, a movie's digital or physical release and the release date of an album or a book end the wait of an earlier search. Something still missing is then searched every few hours for a while.", more = true),
        Setting("release_wait", Kind.SPAN, "First search after a release", "0 – 7 days after the date, so that releases have time to turn up", least = 0.0, most = 7 * DAY, more = true),
        Setting("release_retry", Kind.SPAN, "Then search again every", "1 – 24 hours, only while the file is missing. Uses the search limits.", least = HOUR, most = DAY, more = true),
        Setting("release_retry_for", Kind.SPAN, "Keep that up for", "0 (one search only) – 14 days, then the usual wait applies", least = 0.0, most = 14 * DAY, more = true),
        Setting("max_attempts", Kind.WHOLE, "Attempts before giving up", "1 – 20", least = 1.0, most = 20.0, more = true),
        Setting("exhausted_retry_after", Kind.SPAN, "Retry given-up items after", "0 (never) – 365 days", least = 0.0, most = 365 * DAY, zero = true, more = true),
        Setting("rearm_on_config_change", Kind.SWITCH, "Try given-up items again when the *arr's setup changes", "A quality profile, custom format, indexer or download client that changed (seen at the next full sync) gives exhausted items and upgrade loops a fresh start. Otherwise the instance page offers it with one tap.", more = true),
        Setting("import_timeout", Kind.SPAN, "Stop waiting for an import after", "1 hour – 30 days", least = HOUR, most = 30 * DAY, more = true),
        Setting("season_pack_threshold", Kind.SHARE, "Search a whole season from", "0.1 – 1.0 of its episodes, e.g. 0.5 = half", least = 0.1, most = 1.0, only = "seasons", more = true),
    )),
    SettingGroup("hunting", "Upgrade loops", "An item the *arr imports again and again without fixing it (the release claims English but brings only a commentary track, a bad parse) is no longer searched for a while. The item says what the imports lacked and where they came from.", listOf(
        Setting("loop_imports", Kind.WHOLE, "Imports without a fix before stopping", "0 (never stop) – 20", least = 0.0, most = 20.0),
        Setting("loop_retry_after", Kind.SPAN, "Search such items again after", "0 (never) – 365 days", least = 0.0, most = 365 * DAY, zero = true),
        Setting("loop_block_group", Kind.SWITCH, "Leave out the group behind a loop", "After a loop, the proxy drops that group's releases of the same title (movie or series) for the days below. The item says which group, and you can allow it again.", only = "main"),
        Setting("loop_block_days", Kind.WHOLE, "Leave the group out for", "1 – 365 days", least = 1.0, most = 365.0, only = "main"),
    )),
    SettingGroup("hunting", "Audio languages", "Audio in a language nobody released cannot be found, so searching for it spends indexer budget for nothing. Searches and feeds through the proxy show which languages are out there, per season, and one release ends it. This needs the release filter (recording is enough) and language titles with “Also search by these titles”. A title's page in the Library shows what is known and lets you overrule it.", listOf(
        Setting("dub_mode", Kind.ONE, "Audio no release exists for", "“Only warn” shows it on the item and hunts on.", options = listOf("off" to "Hunt everything", "log" to "Only warn on the item", "on" to "Leave it out of the hunt")),
        Setting("dub_checks_per_day", Kind.WHOLE, "Titles looked up per day", "0 (off) – 1,000. For titles no hunt searches, unmonitored ones first. Each one costs queries on every indexer.", least = 0.0, most = 1000.0),
        Setting("dub_search_days", Kind.WHOLE, "Days of searches before a language counts as not there", "1 – 30", least = 1.0, most = 30.0, more = true),
        Setting("dub_retry_after", Kind.SPAN, "Look for such a language again after", "0 (never) – 365 days", least = 0.0, most = 365 * DAY, zero = true, more = true),
    ), only = "main"),
    SettingGroup("queue", "Queue actions", "Import finished downloads the *arr would not, when Predatarr can verify they are better, and clear out stale downloads. Removing a download takes it out of the *arr and, if enabled, out of the download client. Library files are never deleted by Predatarr, but an import replaces the current file the way any upgrade does.", listOf(
        Setting("queue_mode", Kind.ONE, "Mode", "Propose lists what it would do for you to approve; Automatic acts within the daily limit. Each kind can differ, below.", options = listOf("off" to "Off", "propose" to "Propose (you approve each action)", "auto" to "Automatic")),
        Setting("queue_import", Kind.SWITCH, "Import better downloads", "Only files that fix the target and lose nothing, verified by Predatarr.", only = "video"),
        Setting("queue_remove_failed", Kind.SWITCH, "Remove failed downloads"),
        Setting("queue_remove_stalled", Kind.SWITCH, "Remove stalled downloads"),
        Setting("queue_remove_unimportable", Kind.SWITCH, "Remove downloads that can't be imported", "Finished downloads the *arr won't import and that are provably not better.", only = "video"),
        Setting("queue_remove_not_upgrade", Kind.SWITCH, "Remove downloads that are no upgrade", "Finished downloads the *arr calls no upgrade (e.g. a lower custom format score) and Predatarr finds no better.", only = "video"),
        Setting("queue_not_upgrade_trust_arr", Kind.SWITCH, "Trust the *arr on “Not an upgrade”", "Act on its “Not an upgrade for existing file(s)” at once, without waiting or a check of Predatarr's own, and always blocklist the release. Needs “Remove downloads that are no upgrade”.", more = true, only = "video"),
        Setting("queue_precheck_downloads", Kind.SWITCH, "Check downloads before they finish", "Downloads still in progress that Predatarr finds would be no upgrade are removed and blocklisted, so the data isn't fetched for nothing.", more = true, only = "video"),
        Setting("queue_stalled_after", Kind.SPAN, "Stalled after", "1 hour – 30 days without progress", least = HOUR, most = 30 * DAY, more = true),
        Setting("queue_no_progress_after", Kind.SPAN, "Warn when a download makes no progress for", "0 (no warning) or 1 hour – 30 days. Only a warning on Downloads, the navigation and the overview; nothing is removed.", least = HOUR, most = 30 * DAY, zero = true),
        Setting("queue_remove_no_progress", Kind.SWITCH, "Remove downloads that made no progress", "Downloads still on their way that stood still for the time below, queued ones included. Stalled downloads follow the switches above."),
        Setting("queue_no_progress_remove_after", Kind.SPAN, "Remove after no progress for", "1 hour – 90 days", least = HOUR, most = 90 * DAY, more = true),
        Setting("queue_blocked_after", Kind.SPAN, "Act on a finished download after", "1 hour – 30 days a finished download waits for the *arr's own import", least = HOUR, most = 30 * DAY, more = true, only = "video"),
        Setting("queue_blocklist", Kind.SWITCH, "Blocklist removed releases", "So the same release isn't downloaded again.", more = true),
        Setting("queue_remove_from_client", Kind.SWITCH, "Also remove from the download client", "Deletes the download and its data from the client.", more = true),
        Setting("queue_daily_actions", Kind.WHOLE, "Automatic actions per day", "1 – 1,000, all kinds together; beyond it actions wait for your approval. What you approve doesn't count.", least = 1.0, most = 1000.0),
        Setting("queue_actions_per_scan", Kind.WHOLE, "Actions per scan", "1 – 1,000; approved actions run this many at a time, the rest on the next scan", least = 1.0, most = 1000.0, more = true),
    )),
    SettingGroup("queue", "Who decides each kind", "Let Predatarr act by itself on some kinds and ask you about the rest, for example remove failed downloads by itself but ask before any import. “Like Mode” follows the Mode above. The switches above still turn a kind off, and Mode Off stops them all.", listOf(
        Setting("queue_mode_import", Kind.ONE, "Imports", options = deciders, only = "video"),
        Setting("queue_mode_failed", Kind.ONE, "Failed downloads", options = deciders),
        Setting("queue_mode_stalled", Kind.ONE, "Stalled downloads", options = deciders),
        Setting("queue_mode_no_progress", Kind.ONE, "Downloads without progress", options = deciders),
        Setting("queue_mode_unimportable", Kind.ONE, "Downloads that can't be imported", options = deciders, only = "video"),
        Setting("queue_mode_not_upgrade", Kind.ONE, "Downloads that are no upgrade", options = deciders, only = "video"),
        Setting("queue_mode_pending_not_upgrade", Kind.ONE, "Downloads checked before they finish", options = deciders, only = "video"),
    )),
    SettingGroup("queue", "Sending releases", "Lets you send a saved NZB or a search result to this instance. Normally the *arr chooses what it grabs; a pushed release skips that choice, though the *arr still applies its own profile and says why when it refuses.", listOf(
        Setting("allow_release_push", Kind.SWITCH, "Allow sending releases to this instance", "Off by default. It adds a Send button to the NZB library and the search results. The *arr fetches the NZB from Predatarr, so it must be able to reach it."),
    )),
    SettingGroup("titles", "Language titles", "Find and rename releases named by a title in one of your languages, for the indexers Predatarr proxies. Off changes nothing.", listOf(
        Setting("titles_languages", Kind.LANGUAGES, "Title languages", "Which languages to keep titles in, best first: the first is searched first. The *arr lists titles without a language, so others would pile up; pick at least one."),
        Setting("titles_rewrite", Kind.ONE, "Releases named by a title in these languages", "Look first: “Only record” changes nothing and fills the report on the Titles page.", options = listOf("off" to "Leave names alone", "log" to "Only record what would change", "on" to "Rename to the *arr's title")),
        Setting("titles_expand", Kind.SWITCH, "Also search by these titles", "Extra text searches cost indexer queries; they stop when an indexer is nearly out."),
        Setting("titles_max_extra_queries", Kind.WHOLE, "Extra searches per search", "0 – 6", least = 0.0, most = 6.0, more = true),
        Setting("titles_imdb", Kind.SWITCH, "Read titles from the IMDb dataset", "A weekly download of about 0.5 GB, filtered to your library. Nothing about your library is sent."),
        Setting("titles_wikidata", Kind.SWITCH, "Fill gaps from Wikidata", "Sends the public IMDb, TVDB and TMDB ids of items nothing else resolved to wikidata.org.", more = true),
    )),
    SettingGroup("filter", "Release filter", "Judge each release against this instance's quality profile and custom formats, for the indexers Predatarr proxies. Only releases Predatarr is sure the instance would reject are removed.", listOf(
        Setting("filter_mode", Kind.ONE, "Releases the instance would reject", "Look first: “Only record” changes nothing and fills the report on the Release filter page.", options = listOf("off" to "Pass them on", "log" to "Only record what would be removed", "on" to "Remove them")),
        Setting("filter_upgrades", Kind.SWITCH, "Also remove releases that are no upgrade", "Judged against the item's file. Interactive searches in the *arr then no longer list them either."),
        Setting("filter_rss_items", Kind.ONE, "RSS releases that name a library item", "By that item's profile (and a movie's file) instead of every profile in use. “Only record” lists what that would remove as well on the Release filter page. Needs language titles; a name that could mean another item is judged by every profile.", options = listOf("off" to "Judge by every profile in use", "log" to "Only record what their item would reject", "on" to "Judge by their item")),
        Setting("refuse_no_upgrade_grabs", Kind.SWITCH, "Refuse grabs that cannot improve the item", "Before anything is downloaded: only when Predatarr is sure the release is no better than the file (the same verdict that removes such downloads from the queue). The *arr skips it as gone. Off by default."),
        Setting("check_grab_audio", Kind.SWITCH, "Check a Usenet release's audio before it is downloaded", "Predatarr reads the start of the video from your Usenet providers and refuses a release whose audio tracks surely lack the language its item wants, unless its quality is an upgrade. What it cannot read goes through. Needs a Usenet provider. Off by default."),
    )),
    SettingGroup("formats", "Language formats", "One custom format per wanted language, named “English Audio (predatarr)”, scored in the quality profiles whose items want that language. This changes how the *arr ranks every release in those profiles.", listOf(
        Setting("formats_mode", Kind.ONE, "Changes in the *arr", "Look first: “Propose” shows the plan on its checks page and writes nothing until you apply it.", options = listOf("off" to "Write nothing", "propose" to "Propose, apply by hand", "auto" to "Apply after every sync")),
        Setting("formats_score", Kind.WHOLE, "Score of the most wanted language", "1 – 100,000. Each language the target ranks lower gets a tenth: German + English, German, English gives German 1,000 and English 100. Higher than your other formats' scores makes the language win.", least = 1.0, most = 100000.0, more = true),
        Setting("formats_raise_cutoff", Kind.SWITCH, "Raise “Upgrade Until Custom Format Score” to what the target needs", "The score of its weakest preferred alternative. Otherwise a profile at 0 never upgrades for the language."),
        Setting("formats_allow_upgrades", Kind.SWITCH, "Switch “Upgrades Allowed” on", "Lets the *arr replace files in those profiles for any reason, not only the language.", more = true),
        Setting("formats_profile_language_any", Kind.SWITCH, "Set a Radarr profile's Language to Any", "Radarr's default “Original” rejects an English release of a Japanese movie outright.", only = "radarr"),
    )),
    SettingGroup("delay", "Delay for the wanted language", "One delay profile, marked with the tag “predatarr-delay”, for the assignment tags whose target wants a language other than English. A release that reaches the language's custom-format score skips the wait.", listOf(
        Setting("delay_mode", Kind.ONE, "Changes in the *arr", "Look first: “Propose” shows the plan on its checks page and writes nothing until you apply it.", options = listOf("off" to "Write nothing", "propose" to "Propose, apply by hand", "auto" to "Apply after every sync")),
        Setting("delay_minutes", Kind.WHOLE, "Minutes to wait", "1 – 10,080 (7 days). If nothing in the language comes meanwhile, the *arr takes the best release.", least = 1.0, most = 10080.0),
        Setting("delay_default_profile", Kind.SWITCH, "Also change the default delay profile", "For items without an assignment tag. It applies to every such item; switching it off puts it back."),
    )),
)
