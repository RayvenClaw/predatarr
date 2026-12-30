//! Per-instance settings (SPEC §5.5). Durations are whole seconds.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::time_zone::Zone;

const MIN: u32 = 60;
const HOUR: u32 = 3600;
const DAY: u32 = 86_400;
/// The longest delay profile predatarr sets up. Download links must outlast it.
pub const MAX_DELAY_MINUTES: u32 = 10_080;
/// Every weekday bit, Monday … Sunday.
pub const ALL_DAYS: u32 = 0b111_1111;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFix {
    /// List subtitle findings but never search for them.
    #[default]
    Report,
    /// Search (re-downloads the whole file).
    Search,
    /// Ask Bazarr for just the missing subtitle. Needs the instance's Bazarr connection.
    Bazarr,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    LeastRecentlySearched,
    Random,
    Newest,
    Oldest,
}

/// What queue automation does (docs/specs/queue-automation.md).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueueMode {
    /// Leave the download queue alone.
    #[default]
    Off,
    /// List what it would import or remove; a user approves each one.
    Propose,
    /// Import and remove by itself, within the daily limit.
    Auto,
}

/// How one kind of queue action is decided (docs/specs/queue-automation.md §2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReasonMode {
    /// As `queue_mode` says.
    #[default]
    Inherit,
    /// Proposed for a person to approve, even when `queue_mode` is automatic.
    Propose,
    /// Run by itself within the daily limit, even when `queue_mode` only proposes.
    Auto,
}

/// What the proxy does with releases that carry a library item's alias
/// (docs/specs/language-titles.md §6.6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TitleRewrite {
    /// Leave release names alone.
    Off,
    /// Work out and count the renames, change nothing: look before switching on.
    #[default]
    Log,
    /// Rename the release to the title the *arr expects.
    On,
}

/// What predatarr does with audio upgrades nobody released (docs/specs/dub-availability.md).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DubMode {
    /// Collect nothing, hunt everything.
    Off,
    /// Collect the evidence and warn on the item, hunt everything.
    Log,
    /// Leave out of the hunt what no release exists for.
    #[default]
    On,
}

/// What the proxy does with releases an instance would reject anyway
/// (docs/specs/release-filter.md §7).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    /// Judge nothing.
    #[default]
    Off,
    /// Judge and count what would be removed, remove nothing: look before switching on.
    Log,
    /// Remove them.
    On,
}

/// Whether predatarr manages a setting in the *arr (docs/specs/arr-settings.md §2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrWriteMode {
    /// Write nothing; the plan is shown so the user knows what switching on would do.
    #[default]
    Off,
    /// Compute the plan after every sync; write it only when the user applies it.
    Propose,
    /// Apply the plan after every sync.
    Auto,
}

/// How the hunt schedule window applies (SPEC §5.6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    /// Hunt at any time.
    #[default]
    Always,
    /// Hunt only inside the window.
    OnlyWithin,
    /// Quiet hours: never hunt inside the window.
    NeverWithin,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct InstanceSettings {
    /// Master switch for hunting: off, predatarr sends no searches, rescans or subtitle fetches
    /// for this instance, automatic or manual. Syncing and the queue are unaffected.
    pub hunting_enabled: bool,
    /// Seconds between hunt cycles (300 – 86 400).
    pub cycle_interval: u32,
    /// Seconds between full library syncs (3 600 – 604 800).
    pub full_sync_interval: u32,
    /// Missing items searched per cycle (0 – 100; 0 disables).
    pub batch_missing: u32,
    /// Quality/audio/subtitle items searched per cycle (0 – 100; 0 disables).
    pub batch_upgrade: u32,
    pub hourly_search_cap: u32,
    pub daily_search_cap: u32,
    /// Upgrades (quality, audio, subtitle) the cycle may search for per 24 hours
    /// (1 – 10 000). Missing items and manual hunts don't count.
    pub daily_upgrade_cap: u32,
    /// Skip a cycle while the *arr queue holds at least this many items (0 disables).
    pub max_queue: u32,
    /// Skip a cycle while the *arr queue still has this many GiB to download (0 disables;
    /// 0 – 100 000). Counts bytes, where `max_queue` counts entries.
    pub max_queue_gb: u32,
    /// Seconds an item waits after a search (3 600 – 31 536 000).
    pub item_cooldown: u32,
    /// Each search in a row that brought nothing doubles the wait after the next one, up to
    /// `cooldown_max` (SPEC §5.4). Off: every search waits `item_cooldown`.
    pub cooldown_growth: bool,
    /// The longest a growing wait gets, in seconds (1 d – 365 d). At or below `item_cooldown` the
    /// wait does not grow.
    pub cooldown_max: u32,
    /// Time searches by release dates (SPEC §5.4.1): an episode's air date, a movie's digital and
    /// physical release. A wait from before the date ends with it.
    pub release_timing: bool,
    /// Seconds after its release a missing item is first searched (0 – 7 d).
    pub release_wait: u32,
    /// Seconds between searches of an item that is still missing after that (1 h – 24 h).
    pub release_retry: u32,
    /// Seconds after the first search in which they go on (0 – 14 d; 0: only the one search).
    pub release_retry_for: u32,
    pub max_attempts: u32,
    /// Seconds before an exhausted item is retried (0 = never).
    pub exhausted_retry_after: u32,
    /// Imports without a fix after which an item counts as an upgrade loop and is no longer hunted
    /// (0 – 20; 0 = never).
    pub loop_imports: u32,
    /// Seconds before an item in an upgrade loop is hunted again (0 = never).
    pub loop_retry_after: u32,
    /// After an upgrade loop, leave the releases of the group behind it out for that title (spec
    /// indexer-proxy §5.10). On unless switched off (migration 0120 switched it on everywhere).
    pub loop_block_group: bool,
    /// Days that group stays out (1 – 365).
    pub loop_block_days: u32,
    /// Whether an audio upgrade no release exists for stays out of the hunt.
    pub dub_mode: DubMode,
    /// Days with a working search that did not bring a language before it counts as none found
    /// (1 – 30).
    pub dub_search_days: u32,
    /// Seconds a "none found" lasts after the last search that counted (0 = for ever).
    pub dub_retry_after: u32,
    /// Titles looked up per day that no hunt may ever search, unmonitored ones first (0 – 1 000;
    /// 0 disables). Each one costs indexer queries.
    pub dub_checks_per_day: u32,
    /// Seconds a grab may take to import before the hunt counts as stalled.
    pub import_timeout: u32,
    pub season_pack_threshold: f64,
    pub hunt_missing: bool,
    pub hunt_quality: bool,
    pub hunt_audio: bool,
    pub subtitle_fix: SubtitleFix,
    pub monitored_only: bool,
    pub skip_unreleased: bool,
    pub http_concurrency: u32,
    pub order: Order,
    /// Sonarr: search the episodes of a series that mostly meets its target before others, so
    /// the last English or Japanese episodes of an otherwise German series are fixed first.
    pub series_stragglers_first: bool,
    /// Search upgrades by how likely a search is to fix them, from what past searches of the season,
    /// the series and titles of the same target and original language brought (SPEC §5.2.1).
    pub hunt_by_chance: bool,
    /// Percent of a day's automatic searches kept for long shots, upgrades less than half as likely
    /// as the average (0 – 100; 0 never searches them, 100 sets no limit). Needs `hunt_by_chance`.
    pub long_shot_share: u32,
    pub queue_mode: QueueMode,
    /// Import finished downloads the *arr would not, when they are verifiably better.
    pub queue_import: bool,
    /// Remove downloads the download client reports as failed.
    pub queue_remove_failed: bool,
    /// Remove downloads that made no progress for `queue_stalled_after`.
    pub queue_remove_stalled: bool,
    /// Remove finished downloads the *arr won't import and that are not better.
    pub queue_remove_unimportable: bool,
    /// Remove finished downloads the *arr calls no upgrade ("Not a Custom
    /// Format upgrade…") when predatarr finds them no better either.
    pub queue_remove_not_upgrade: bool,
    /// Act on the *arr's own "Not an upgrade for existing … file(s)" at once, without waiting
    /// for `queue_blocked_after` or for predatarr's own comparison to agree, and always
    /// blocklist the release. Only with `queue_remove_not_upgrade`.
    pub queue_not_upgrade_trust_arr: bool,
    /// Check downloads still in progress against the item's target and
    /// remove (and blocklist) the ones that would be no upgrade, before the
    /// data is fetched for nothing.
    pub queue_precheck_downloads: bool,
    /// Seconds without progress before a download counts as stalled (3 600 – 2 592 000).
    pub queue_stalled_after: u32,
    /// Seconds a finished download waits for the *arr to import it before
    /// predatarr steps in (3 600 – 2 592 000).
    pub queue_blocked_after: u32,
    /// Blocklist the release when removing it, so it isn't grabbed again.
    pub queue_blocklist: bool,
    /// Also remove the download (and its data) from the download client.
    pub queue_remove_from_client: bool,
    /// How imports (`better_download`, `arr_upgrade`) are decided; `inherit` follows `queue_mode`.
    pub queue_mode_import: ReasonMode,
    /// How removals of failed downloads are decided.
    pub queue_mode_failed: ReasonMode,
    /// How removals of stalled downloads are decided.
    pub queue_mode_stalled: ReasonMode,
    /// How removals of finished downloads that can't be imported are decided.
    pub queue_mode_unimportable: ReasonMode,
    /// How removals of finished downloads that are no upgrade are decided.
    pub queue_mode_not_upgrade: ReasonMode,
    /// How removals of downloads in progress that would be no upgrade are decided.
    pub queue_mode_pending_not_upgrade: ReasonMode,
    /// How removals of downloads that made no progress are decided.
    pub queue_mode_no_progress: ReasonMode,
    /// Seconds without progress before a download in the *arr queue is shown with a warning
    /// (3 600 – 2 592 000; 0 switches the warning off). Only warns: nothing is removed.
    pub queue_no_progress_after: u32,
    /// Remove downloads that made no progress for `queue_no_progress_remove_after` and are not
    /// yet counted as stalled (queued ones, or any when `queue_stalled_after` is longer).
    pub queue_remove_no_progress: bool,
    /// Seconds without progress before such a download is removed (3 600 – 7 776 000).
    pub queue_no_progress_remove_after: u32,
    /// Automatic imports and removals per 24 hours, all kinds together (1 – 1 000). Actions a
    /// person approved don't count.
    pub queue_daily_actions: u32,
    /// Approved imports and removals run per scan (1 – 1 000); the rest wait for the next scan.
    pub queue_actions_per_scan: u32,
    /// Whether the window below allows hunting, forbids it, or is ignored.
    pub window_mode: WindowMode,
    /// Window start, minutes after local midnight (0 – 1 439).
    pub window_start: u32,
    /// Window end, minutes after local midnight (0 – 1 439). Earlier than the
    /// start means the window runs past midnight; equal to it is invalid.
    pub window_end: u32,
    /// Days the window starts on: bit 0 Monday … bit 6 Sunday (1 – 127).
    pub window_days: u32,
    /// The time zone the window is in, as an IANA name (`Europe/Berlin`); it follows daylight
    /// saving time. Empty: `window_utc_offset` counts instead.
    pub window_time_zone: String,
    /// Local time as a fixed offset from UTC in minutes (-720 – 840), used without a
    /// `window_time_zone`. It does not follow daylight saving time.
    pub window_utc_offset: i32,
    /// Let a fresh release check (SPEC §6.4) steer the cycle: items where no
    /// fixing release was found are skipped, items with one go first.
    pub use_release_checks: bool,
    /// Seconds a release check stays valid (3 600 – 2 592 000).
    pub release_check_valid_for: u32,
    /// Items per cycle asked of Bazarr when `subtitle_fix` is `bazarr` (0 – 50; 0 disables).
    pub bazarr_batch: u32,
    /// Items asked of Bazarr per 24 hours (1 – 1 000). Subtitle providers have download limits.
    pub bazarr_daily_cap: u32,
    /// Seconds to wait for Bazarr to fetch a subtitle before giving up (60 – 3 600).
    pub bazarr_wait: u32,
    /// Local language titles (docs/specs/language-titles.md): master switch. Off changes nothing.
    pub titles_enabled: bool,
    /// What to do with releases named by a title in one of `titles_languages`.
    pub titles_rewrite: TitleRewrite,
    /// Also search by the item's titles in `titles_languages`, not only by id.
    pub titles_expand: bool,
    /// Text searches added to an id search (0 – 6).
    pub titles_max_extra_queries: u32,
    /// Read titles from the IMDb dataset (one weekly bulk download).
    pub titles_imdb: bool,
    /// Look up what IMDb lacks on Wikidata (sends public ids of unresolved items).
    pub titles_wikidata: bool,
    /// Languages to keep titles in, as ISO 639-1 codes (`GET /titles/languages` lists them):
    /// at least one, each once.
    #[schema(min_items = 1, max_items = 64)]
    pub titles_languages: Vec<String>,
    /// Release filter (docs/specs/release-filter.md): drop releases the instance would reject anyway.
    pub filter_mode: FilterMode,
    /// Also drop releases that are surely no upgrade of the item's file (hides them from
    /// interactive searches too).
    pub filter_upgrades: bool,
    /// Judge an RSS release that surely names one library item by that item's profile (and a
    /// movie's file) instead of by every profile in use. `log`: only record what that would remove
    /// as well. Needs language titles, and `filter_mode` still decides whether anything is removed.
    pub filter_rss_items: FilterMode,
    /// Refuse a grab that surely cannot improve its item before any bytes are fetched (opt-in;
    /// docs/specs/queue-automation.md §11). Off: the *arr gets every release it asks for.
    #[serde(default)]
    pub refuse_no_upgrade_grabs: bool,
    /// Read the audio languages of a Usenet release before the *arr gets it, and refuse one that
    /// surely lacks what its item wants (opt-in; docs/specs/indexer-proxy.md §5.8.1).
    #[serde(default)]
    pub check_grab_audio: bool,
    /// Language custom formats (docs/specs/arr-language-formats.md). A restore keeps the local mode.
    pub formats_mode: ArrWriteMode,
    /// The score of the most wanted language's format in the profiles that want it (1 – 100 000);
    /// each language ranked below it in the target gets a tenth of the one above.
    pub formats_score: u32,
    /// Raise a profile's "Upgrade Until Custom Format Score" to the score of its targets' weakest
    /// preferred alternative when it is lower.
    pub formats_raise_cutoff: bool,
    /// Switch "Upgrades Allowed" on in the profiles that want a language.
    pub formats_allow_upgrades: bool,
    /// Radarr: set a profile's language to Any where it would reject the wanted language.
    pub formats_profile_language_any: bool,
    /// Delay profiles (docs/specs/arr-delay-profiles.md). A restore keeps the local mode.
    pub delay_mode: ArrWriteMode,
    /// Minutes the *arr waits before grabbing a release in another language (1 – 10 080).
    pub delay_minutes: u32,
    /// Also set the user's default delay profile, for items without an assignment tag.
    pub delay_default_profile: bool,
    /// Hold automatic searches back while the *arr's health list says it cannot search
    /// (docs/specs/arr-health.md §4).
    pub health_gate: bool,
    /// Also hold them back while the *arr says no download client works (the same list, §4): a grab
    /// would have nowhere to go, and the item would be charged an attempt for it.
    pub download_client_gate: bool,
    /// Also hold them back while the *arr says it cannot import (a root folder or mount missing, a
    /// remote path mapping that does not fit, completed download handling off; §4). Off: one
    /// missing root folder of several would stop all hunting.
    pub import_gate: bool,
    /// Hold automatic searches back while the download client linked to the instance (its queue is
    /// read, queue-automation §5.10) is paused or out of disk space. Without a linked client it does
    /// nothing; linking one is the opt-in.
    pub client_gate: bool,
    /// When the *arr's setup changes (a quality profile, custom format, indexer or download
    /// client), give the exhausted and looping items another chance at once. Off for instances that
    /// existed when it came; on for new ones.
    pub rearm_on_config_change: bool,
    /// Allow sending a saved NZB or a search result to this instance through its release push
    /// (docs/specs/nzb-library.md, "Sending a release on"). Off: it bypasses the *arr choosing.
    pub allow_release_push: bool,
}

impl Default for InstanceSettings {
    fn default() -> Self {
        Self {
            hunting_enabled: true,
            cycle_interval: 15 * MIN,
            full_sync_interval: DAY,
            batch_missing: 5,
            batch_upgrade: 5,
            hourly_search_cap: 20,
            daily_search_cap: 200,
            daily_upgrade_cap: 50,
            max_queue: 10,
            max_queue_gb: 0,
            item_cooldown: 7 * DAY,
            cooldown_growth: true,
            cooldown_max: 60 * DAY,
            release_timing: true,
            release_wait: 6 * HOUR,
            release_retry: 2 * HOUR,
            release_retry_for: DAY,
            max_attempts: 3,
            exhausted_retry_after: 30 * DAY,
            loop_imports: 3,
            loop_retry_after: 60 * DAY,
            loop_block_group: true,
            loop_block_days: 30,
            dub_mode: DubMode::On,
            dub_search_days: 3,
            dub_retry_after: 60 * DAY,
            dub_checks_per_day: 48,
            import_timeout: 48 * HOUR,
            season_pack_threshold: 0.5,
            hunt_missing: true,
            hunt_quality: true,
            hunt_audio: true,
            subtitle_fix: SubtitleFix::Report,
            monitored_only: true,
            skip_unreleased: true,
            http_concurrency: 4,
            order: Order::LeastRecentlySearched,
            series_stragglers_first: true,
            hunt_by_chance: true,
            long_shot_share: 20,
            queue_mode: QueueMode::Off,
            queue_import: true,
            queue_remove_failed: true,
            queue_remove_stalled: true,
            queue_remove_unimportable: false,
            queue_remove_not_upgrade: true,
            queue_not_upgrade_trust_arr: false,
            queue_precheck_downloads: false,
            queue_stalled_after: DAY,
            queue_blocked_after: 6 * HOUR,
            queue_blocklist: true,
            queue_remove_from_client: true,
            queue_mode_import: ReasonMode::Inherit,
            queue_mode_failed: ReasonMode::Inherit,
            queue_mode_stalled: ReasonMode::Inherit,
            queue_mode_unimportable: ReasonMode::Inherit,
            queue_mode_not_upgrade: ReasonMode::Inherit,
            queue_mode_pending_not_upgrade: ReasonMode::Inherit,
            queue_mode_no_progress: ReasonMode::Inherit,
            queue_no_progress_after: 6 * HOUR,
            queue_remove_no_progress: false,
            queue_no_progress_remove_after: 3 * DAY,
            queue_daily_actions: 25,
            queue_actions_per_scan: 10,
            window_mode: WindowMode::Always,
            window_start: 18 * 60,
            window_end: 23 * 60,
            window_days: ALL_DAYS,
            window_time_zone: String::new(),
            window_utc_offset: 0,
            use_release_checks: true,
            release_check_valid_for: 3 * DAY,
            bazarr_batch: 5,
            bazarr_daily_cap: 50,
            bazarr_wait: 10 * MIN,
            titles_enabled: false,
            titles_rewrite: TitleRewrite::Log,
            titles_expand: true,
            titles_max_extra_queries: 3,
            titles_imdb: true,
            titles_wikidata: false,
            titles_languages: vec!["en".into()],
            filter_mode: FilterMode::Off,
            filter_upgrades: true,
            filter_rss_items: FilterMode::Log,
            refuse_no_upgrade_grabs: false,
            check_grab_audio: false,
            formats_mode: ArrWriteMode::Off,
            formats_score: 1000,
            formats_raise_cutoff: true,
            formats_allow_upgrades: false,
            formats_profile_language_any: true,
            delay_mode: ArrWriteMode::Off,
            delay_minutes: 360,
            delay_default_profile: false,
            health_gate: true,
            download_client_gate: true,
            import_gate: false,
            client_gate: true,
            rearm_on_config_change: true,
            allow_release_push: false,
        }
    }
}

fn range(value: u32, lo: u32, hi: u32, msg: &'static str) -> Result<(), &'static str> {
    if (lo..=hi).contains(&value) { Ok(()) } else { Err(msg) }
}

impl InstanceSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        range(self.cycle_interval, 5 * MIN, DAY, "cycle_interval must be 5 min – 24 h.")?;
        range(self.full_sync_interval, HOUR, 7 * DAY, "full_sync_interval must be 1 h – 7 d.")?;
        range(self.batch_missing, 0, 100, "batch_missing must be 0 – 100.")?;
        range(self.batch_upgrade, 0, 100, "batch_upgrade must be 0 – 100.")?;
        range(self.hourly_search_cap, 1, 1000, "hourly_search_cap must be 1 – 1000.")?;
        range(self.daily_search_cap, 1, 10_000, "daily_search_cap must be 1 – 10 000.")?;
        range(self.daily_upgrade_cap, 1, 10_000, "daily_upgrade_cap must be 1 – 10 000.")?;
        range(self.max_queue, 0, 1000, "max_queue must be 0 – 1000.")?;
        range(self.max_queue_gb, 0, 100_000, "max_queue_gb must be 0 – 100 000.")?;
        range(self.item_cooldown, HOUR, 365 * DAY, "item_cooldown must be 1 h – 365 d.")?;
        range(self.cooldown_max, DAY, 365 * DAY, "cooldown_max must be 1 – 365 d.")?;
        range(self.release_wait, 0, 7 * DAY, "release_wait must be 0 – 7 d.")?;
        range(self.release_retry, HOUR, DAY, "release_retry must be 1 h – 24 h.")?;
        range(self.release_retry_for, 0, 14 * DAY, "release_retry_for must be 0 – 14 d.")?;
        range(self.long_shot_share, 0, 100, "long_shot_share must be 0 – 100 percent.")?;
        range(self.max_attempts, 1, 20, "max_attempts must be 1 – 20.")?;
        range(self.exhausted_retry_after, 0, 365 * DAY, "exhausted_retry_after must be 0 – 365 d.")?;
        range(self.loop_imports, 0, 20, "loop_imports must be 0 – 20.")?;
        range(self.loop_retry_after, 0, 365 * DAY, "loop_retry_after must be 0 – 365 d.")?;
        range(self.loop_block_days, 1, 365, "loop_block_days must be 1 – 365.")?;
        range(self.dub_search_days, 1, 30, "dub_search_days must be 1 – 30.")?;
        range(self.dub_retry_after, 0, 365 * DAY, "dub_retry_after must be 0 – 365 d.")?;
        range(self.dub_checks_per_day, 0, 1000, "dub_checks_per_day must be 0 – 1 000.")?;
        range(self.import_timeout, HOUR, 30 * DAY, "import_timeout must be 1 h – 30 d.")?;
        if !(0.1..=1.0).contains(&self.season_pack_threshold) {
            return Err("season_pack_threshold must be 0.1 – 1.0.");
        }
        range(self.http_concurrency, 1, 16, "http_concurrency must be 1 – 16.")?;
        range(self.queue_stalled_after, HOUR, 30 * DAY, "queue_stalled_after must be 1 h – 30 d.")?;
        range(self.queue_blocked_after, HOUR, 30 * DAY, "queue_blocked_after must be 1 h – 30 d.")?;
        if self.queue_no_progress_after != 0 {
            range(self.queue_no_progress_after, HOUR, 30 * DAY, "queue_no_progress_after must be 0 or 1 h – 30 d.")?;
        }
        range(
            self.queue_no_progress_remove_after,
            HOUR,
            90 * DAY,
            "queue_no_progress_remove_after must be 1 h – 90 d.",
        )?;
        range(self.queue_daily_actions, 1, 1000, "queue_daily_actions must be 1 – 1 000.")?;
        range(self.queue_actions_per_scan, 1, 1000, "queue_actions_per_scan must be 1 – 1 000.")?;
        range(self.window_start, 0, 1439, "window_start must be 0 – 1 439 minutes after midnight.")?;
        range(self.window_end, 0, 1439, "window_end must be 0 – 1 439 minutes after midnight.")?;
        if self.window_start == self.window_end {
            return Err("window_start and window_end must differ.");
        }
        range(self.window_days, 1, ALL_DAYS, "window_days must select at least one day.")?;
        if !self.window_time_zone.is_empty() && Zone::named(&self.window_time_zone).is_none() {
            return Err("window_time_zone must be an IANA time zone name such as Europe/Berlin, or empty.");
        }
        if !(-720..=840).contains(&self.window_utc_offset) {
            return Err("window_utc_offset must be -720 – 840 minutes.");
        }
        range(self.release_check_valid_for, HOUR, 30 * DAY, "release_check_valid_for must be 1 h – 30 d.")?;
        range(self.bazarr_batch, 0, 50, "bazarr_batch must be 0 – 50.")?;
        range(self.bazarr_daily_cap, 1, 1000, "bazarr_daily_cap must be 1 – 1 000.")?;
        range(self.bazarr_wait, MIN, HOUR, "bazarr_wait must be 1 min – 1 h.")?;
        range(self.titles_max_extra_queries, 0, 6, "titles_max_extra_queries must be 0 – 6.")?;
        range(self.formats_score, 1, 100_000, "formats_score must be 1 – 100 000.")?;
        range(self.delay_minutes, 1, MAX_DELAY_MINUTES, "delay_minutes must be 1 – 10 080 (7 days).")?;
        let langs = &self.titles_languages;
        if langs.is_empty() {
            return Err("At least one title language must stay on.");
        }
        if langs.iter().any(|c| crate::titles::lang::find(c).is_none()) {
            return Err("titles_languages holds a language titles cannot be kept in.");
        }
        if langs.iter().enumerate().any(|(i, c)| langs[..i].contains(c)) {
            return Err("titles_languages lists a language twice.");
        }
        Ok(())
    }

    /// Apply a partial JSON object on top of `self`, then validate.
    pub fn patched(&self, patch: &serde_json::Value) -> Result<Self, &'static str> {
        let Some(patch) = patch.as_object() else { return Err("settings must be an object.") };
        let mut merged = serde_json::to_value(self).map_err(|_| "settings are invalid.")?;
        let obj = merged.as_object_mut().ok_or("settings are invalid.")?;
        for (k, v) in patch {
            if !obj.contains_key(k) {
                return Err("settings contain an unknown field.");
            }
            obj.insert(k.clone(), v.clone());
        }
        let next: Self = serde_json::from_value(merged).map_err(|_| "settings have a value of the wrong type.")?;
        next.validate()?;
        Ok(next)
    }

    /// Is `now` (Unix seconds) inside the window? The window belongs to the day it
    /// starts on, so a night window that runs past midnight on Friday ends
    /// Saturday morning. It goes by the wall clock, also on the day the clocks change.
    pub fn in_window(&self, now: i64) -> bool {
        let local = self.window_zone().local(now);
        let minute = (local.rem_euclid(86_400) / 60) as u32;
        // 1970-01-01 was a Thursday; Monday is 0.
        let weekday = (local.div_euclid(86_400) + 3).rem_euclid(7) as u32;
        let on = |day: u32| self.window_days & (1 << day) != 0;
        if self.window_start < self.window_end {
            on(weekday) && (self.window_start..self.window_end).contains(&minute)
        } else {
            (on(weekday) && minute >= self.window_start) || (on((weekday + 6) % 7) && minute < self.window_end)
        }
    }

    fn window_zone(&self) -> Zone {
        Zone::of(&self.window_time_zone, self.window_utc_offset)
    }

    /// Seconds an item waits after a search that brought nothing, when `empty` searches in a row
    /// brought nothing before it: `item_cooldown` doubled `empty` times, at most `cooldown_max`
    /// (never less than `item_cooldown`). Without `cooldown_growth`, `item_cooldown`.
    pub fn empty_search_wait(&self, empty: i64) -> i64 {
        let base = i64::from(self.item_cooldown);
        if !self.cooldown_growth || empty <= 0 {
            return base;
        }
        let grown = base.saturating_mul(1_i64 << empty.min(32));
        grown.min(i64::from(self.cooldown_max)).max(base)
    }

    /// May the hunt send commands at `now`? Manual hunts ignore the schedule window, not the
    /// master switch.
    pub fn hunting_allowed(&self, now: i64) -> bool {
        self.hunting_enabled && self.schedule_allows(now)
    }

    /// Share of a week hunting is allowed, 0 – 1, read off every quarter of an hour.
    pub fn hunting_share(&self) -> f64 {
        const SLOT: i64 = 900;
        const SLOTS: i64 = 7 * 24 * 4;
        let open = (0..SLOTS).filter(|i| self.hunting_allowed(i * SLOT)).count();
        open as f64 / SLOTS as f64
    }

    /// Does the schedule window alone allow hunting at `now`?
    pub fn schedule_allows(&self, now: i64) -> bool {
        match self.window_mode {
            WindowMode::Always => true,
            WindowMode::OnlyWithin => self.in_window(now),
            WindowMode::NeverWithin => !self.in_window(now),
        }
    }

    /// When `hunting_allowed` next changes, within the next eight days.
    pub fn next_window_change(&self, now: i64) -> Option<i64> {
        if self.window_mode == WindowMode::Always || !self.hunting_enabled {
            return None;
        }
        let allowed = self.hunting_allowed(now);
        let zone = self.window_zone();
        let today = zone.local(now).div_euclid(86_400);
        let edges = (today - 1..=today + 8)
            .flat_map(|day| [self.window_start, self.window_end].map(|m| day * 86_400 + i64::from(m) * 60));
        zone.moments(now, edges).into_iter().find(|&t| self.hunting_allowed(t) != allowed)
    }

    /// How an action for `reason` (src/queue/engine.rs `reason`) is decided: `queue_mode` is the
    /// master switch (off stops every kind) and the default; a kind's own mode overrides it.
    /// Actions a person asked for are never automatic.
    pub fn queue_mode_for(&self, reason: &str) -> QueueMode {
        let own = match reason {
            "better_download" | "arr_upgrade" | "episode_offset" => self.queue_mode_import,
            "failed" => self.queue_mode_failed,
            "stalled" => self.queue_mode_stalled,
            "unimportable" => self.queue_mode_unimportable,
            "not_upgrade" => self.queue_mode_not_upgrade,
            "pending_not_upgrade" => self.queue_mode_pending_not_upgrade,
            "no_progress" => self.queue_mode_no_progress,
            _ => ReasonMode::Propose,
        };
        match (self.queue_mode, own) {
            (QueueMode::Off, _) => QueueMode::Off,
            (mode, ReasonMode::Inherit) => mode,
            (_, ReasonMode::Propose) => QueueMode::Propose,
            (_, ReasonMode::Auto) => QueueMode::Auto,
        }
    }

    /// Does any kind of action run by itself?
    pub fn queue_auto_any(&self) -> bool {
        ["better_download", "failed", "stalled", "unimportable", "not_upgrade", "pending_not_upgrade", "no_progress"]
            .iter()
            .any(|r| self.queue_mode_for(r) == QueueMode::Auto)
    }

    /// Take over how `local` decides queue actions: a restore never turns automation on or off.
    pub fn keep_queue_modes(&mut self, local: &Self) {
        self.queue_mode = local.queue_mode;
        self.queue_mode_import = local.queue_mode_import;
        self.queue_mode_failed = local.queue_mode_failed;
        self.queue_mode_stalled = local.queue_mode_stalled;
        self.queue_mode_unimportable = local.queue_mode_unimportable;
        self.queue_mode_not_upgrade = local.queue_mode_not_upgrade;
        self.queue_mode_pending_not_upgrade = local.queue_mode_pending_not_upgrade;
        self.queue_mode_no_progress = local.queue_mode_no_progress;
    }

    /// Stored settings; falls back to defaults if the row is somehow invalid.
    pub fn from_db(json: &str) -> Self {
        serde_json::from_str::<Self>(json).ok().filter(|s| s.validate().is_ok()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn turning_hunting_off_closes_it_whatever_the_schedule_says() {
        let on = InstanceSettings::default();
        assert!(on.hunting_allowed(0));
        let off = on.patched(&json!({ "hunting_enabled": false })).unwrap();
        assert!(!off.hunting_allowed(0));
        assert!(off.schedule_allows(0), "the window alone still allows");
        assert_eq!(off.next_window_change(0), None);
    }

    #[test]
    fn defaults_are_valid() {
        InstanceSettings::default().validate().unwrap();
    }

    #[test]
    fn ranges() {
        let base = InstanceSettings::default();
        let bad = [
            json!({ "cycle_interval": 299 }),
            json!({ "cycle_interval": 86_401 }),
            json!({ "full_sync_interval": 3599 }),
            json!({ "batch_missing": 101 }),
            json!({ "hourly_search_cap": 0 }),
            json!({ "daily_search_cap": 10_001 }),
            json!({ "daily_upgrade_cap": 0 }),
            json!({ "daily_upgrade_cap": 10_001 }),
            json!({ "max_queue": 1001 }),
            json!({ "max_queue_gb": 100_001 }),
            json!({ "item_cooldown": 3599 }),
            json!({ "cooldown_max": 86_399 }),
            json!({ "cooldown_max": 365 * 86_400 + 1 }),
            json!({ "cooldown_growth": 1 }),
            json!({ "release_wait": 7 * 86_400 + 1 }),
            json!({ "release_retry": 3599 }),
            json!({ "release_retry": 86_401 }),
            json!({ "release_retry_for": 14 * 86_400 + 1 }),
            json!({ "max_attempts": 0 }),
            json!({ "max_attempts": 21 }),
            json!({ "exhausted_retry_after": 365 * 86_400 + 1 }),
            json!({ "loop_imports": 21 }),
            json!({ "loop_retry_after": 365 * 86_400 + 1 }),
            json!({ "import_timeout": 30 * 86_400 + 1 }),
            json!({ "season_pack_threshold": 0.05 }),
            json!({ "season_pack_threshold": 1.5 }),
            json!({ "http_concurrency": 17 }),
            json!({ "queue_stalled_after": 3599 }),
            json!({ "queue_blocked_after": 30 * 86_400 + 1 }),
            json!({ "queue_no_progress_after": 3599 }),
            json!({ "queue_no_progress_after": 30 * 86_400 + 1 }),
            json!({ "queue_no_progress_remove_after": 3599 }),
            json!({ "queue_no_progress_remove_after": 90 * 86_400 + 1 }),
            json!({ "queue_daily_actions": 0 }),
            json!({ "queue_daily_actions": 1001 }),
            json!({ "queue_actions_per_scan": 0 }),
            json!({ "queue_actions_per_scan": 1001 }),
            json!({ "queue_mode": "sometimes" }),
            json!({ "batch_missing": -1 }),
            json!({ "batch_missing": "5" }),
            json!({ "order": "sideways" }),
            json!({ "nope": 1 }),
            json!([1]),
        ];
        for patch in bad {
            assert!(base.patched(&patch).is_err(), "{patch}");
        }
        let good = base
            .patched(
                &json!({ "batch_missing": 0, "exhausted_retry_after": 0, "order": "random", "subtitle_fix": "search" }),
            )
            .unwrap();
        assert_eq!((good.batch_missing, good.order, good.subtitle_fix), (0, Order::Random, SubtitleFix::Search));
        assert_eq!(good.batch_upgrade, 5, "untouched fields keep their value");
    }

    #[test]
    fn empty_searches_wait_longer_each_time_up_to_the_cap() {
        let s = InstanceSettings { item_cooldown: 4 * DAY, ..InstanceSettings::default() };
        let days: Vec<i64> = (0..7).map(|n| s.empty_search_wait(n) / i64::from(DAY)).collect();
        assert_eq!(days, [4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(s.empty_search_wait(10_000), 60 * i64::from(DAY), "no overflow");
        let off = InstanceSettings { cooldown_growth: false, ..s.clone() };
        assert_eq!(off.empty_search_wait(5), 4 * i64::from(DAY));
        // A cap below the base wait means no growth, never a shorter wait.
        let low = InstanceSettings { item_cooldown: 90 * DAY, ..s };
        assert_eq!(low.empty_search_wait(3), 90 * i64::from(DAY));
    }

    /// 2026-10-19 00:00 UTC, a Monday.
    const MON_0000: i64 = 1_792_368_000;

    fn windowed(mode: WindowMode, start: u32, end: u32, days: u32, offset: i32) -> InstanceSettings {
        InstanceSettings {
            window_mode: mode,
            window_start: start,
            window_end: end,
            window_days: days,
            window_utc_offset: offset,
            ..InstanceSettings::default()
        }
    }

    #[test]
    fn window_inside_a_day() {
        let s = windowed(WindowMode::OnlyWithin, 60, 7 * 60, ALL_DAYS, 0);
        assert!(!s.in_window(MON_0000 + 59 * 60));
        assert!(s.in_window(MON_0000 + 60 * 60));
        assert!(s.in_window(MON_0000 + 7 * 3600 - 1));
        assert!(!s.in_window(MON_0000 + 7 * 3600));
        assert!(s.hunting_allowed(MON_0000 + 3600) && !s.hunting_allowed(MON_0000 + 8 * 3600));
        let quiet = InstanceSettings { window_mode: WindowMode::NeverWithin, ..s };
        assert!(!quiet.hunting_allowed(MON_0000 + 3600) && quiet.hunting_allowed(MON_0000 + 8 * 3600));
        assert!(InstanceSettings::default().hunting_allowed(MON_0000));
    }

    #[test]
    fn window_across_midnight_belongs_to_its_start_day() {
        // Friday 22:00 – 06:00 only.
        let s = windowed(WindowMode::OnlyWithin, 22 * 60, 6 * 60, 1 << 4, 0);
        let fri = MON_0000 + 4 * 86_400;
        assert!(!s.in_window(fri + 21 * 3600));
        assert!(s.in_window(fri + 23 * 3600));
        assert!(s.in_window(fri + 86_400 + 5 * 3600), "Saturday morning is still Friday's window");
        assert!(!s.in_window(fri + 86_400 + 6 * 3600));
        assert!(!s.in_window(fri + 86_400 + 23 * 3600), "Saturday night is not");
        assert!(!s.in_window(MON_0000 + 3 * 3600), "Monday 03:00 follows a Sunday that is off");
    }

    #[test]
    fn window_follows_the_utc_offset() {
        // 18:00 – 23:00 at UTC+2 is 16:00 – 21:00 UTC.
        let s = windowed(WindowMode::NeverWithin, 18 * 60, 23 * 60, ALL_DAYS, 120);
        assert!(!s.hunting_allowed(MON_0000 + 16 * 3600));
        assert!(s.hunting_allowed(MON_0000 + 15 * 3600 + 59 * 60));
        assert!(s.hunting_allowed(MON_0000 + 21 * 3600));
        // UTC-5: Monday 02:00 UTC is still Sunday 21:00 locally.
        let west = windowed(WindowMode::OnlyWithin, 20 * 60, 23 * 60, 1 << 6, -300);
        assert!(west.in_window(MON_0000 + 2 * 3600));
        assert!(!west.in_window(MON_0000 + 5 * 3600));
    }

    #[test]
    fn window_in_a_time_zone_follows_the_clock_change() {
        let at = |s: &str| crate::date::parse_rfc3339(s).unwrap();
        // Quiet 18:00 – 23:00 in Berlin; the fixed offset no longer counts.
        let s = InstanceSettings {
            window_time_zone: "Europe/Berlin".into(),
            ..windowed(WindowMode::NeverWithin, 18 * 60, 23 * 60, ALL_DAYS, -300)
        };
        let next = |now| s.next_window_change(at(now)).unwrap();
        assert_eq!(next("2027-01-10T12:00:00Z"), at("2027-01-10T17:00:00Z"));
        assert_eq!(next("2027-07-10T12:00:00Z"), at("2027-07-10T16:00:00Z"));
        assert_eq!(next("2027-07-10T16:00:00Z"), at("2027-07-10T21:00:00Z"));
        // The evening before the change, and across it.
        assert_eq!(next("2027-03-27T12:00:00Z"), at("2027-03-27T17:00:00Z"));
        assert_eq!(next("2027-03-27T22:00:00Z"), at("2027-03-28T16:00:00Z"));
        assert!(s.hunting_allowed(at("2027-07-10T15:59:59Z")) && !s.hunting_allowed(at("2027-07-10T16:00:00Z")));
        // A window that starts in the skipped hour starts with the change.
        let night = InstanceSettings { window_mode: WindowMode::OnlyWithin, window_start: 150, window_end: 300, ..s };
        let change = at("2027-03-28T01:00:00Z");
        assert!(!night.in_window(change - 1) && night.in_window(change));
        assert_eq!(night.next_window_change(at("2027-03-28T00:00:00Z")), Some(change));
    }

    #[test]
    fn next_change_finds_the_edge() {
        let s = windowed(WindowMode::NeverWithin, 18 * 60, 23 * 60, ALL_DAYS, 0);
        assert_eq!(s.next_window_change(MON_0000 + 10 * 3600), Some(MON_0000 + 18 * 3600));
        assert_eq!(s.next_window_change(MON_0000 + 19 * 3600), Some(MON_0000 + 23 * 3600));
        assert_eq!(InstanceSettings::default().next_window_change(MON_0000), None);
        // Only Friday: from Monday the next change is Friday's start.
        let fri = windowed(WindowMode::OnlyWithin, 22 * 60, 23 * 60, 1 << 4, 0);
        assert_eq!(fri.next_window_change(MON_0000), Some(MON_0000 + 4 * 86_400 + 22 * 3600));
        // Offsets move the edges with them.
        let east = windowed(WindowMode::NeverWithin, 18 * 60, 23 * 60, ALL_DAYS, 120);
        assert_eq!(east.next_window_change(MON_0000), Some(MON_0000 + 16 * 3600));
    }

    #[test]
    fn window_ranges() {
        let base = InstanceSettings::default();
        for bad in [
            json!({ "window_start": 1440 }),
            json!({ "window_end": 1440 }),
            json!({ "window_start": 60, "window_end": 60 }),
            json!({ "window_days": 0 }),
            json!({ "window_days": 128 }),
            json!({ "window_utc_offset": 841 }),
            json!({ "window_utc_offset": -721 }),
            json!({ "window_time_zone": "Europe/Nowhere" }),
            json!({ "window_time_zone": null }),
            json!({ "window_mode": "sometimes" }),
            json!({ "release_check_valid_for": 3599 }),
            json!({ "release_check_valid_for": 30 * 86_400 + 1 }),
            json!({ "use_release_checks": "yes" }),
            json!({ "series_stragglers_first": 1 }),
            json!({ "hunt_by_chance": 1 }),
            json!({ "long_shot_share": 101 }),
            json!({ "bazarr_batch": 51 }),
            json!({ "bazarr_daily_cap": 0 }),
            json!({ "bazarr_daily_cap": 1001 }),
            json!({ "bazarr_wait": 59 }),
            json!({ "bazarr_wait": 3601 }),
            json!({ "titles_max_extra_queries": 7 }),
            json!({ "titles_rewrite": "maybe" }),
            json!({ "titles_languages": [] }),
            json!({ "titles_languages": ["de", "xx"] }),
            json!({ "titles_languages": ["de", "de"] }),
            json!({ "titles_languages": ["DE"] }),
            json!({ "titles_languages": "de" }),
            json!({ "titles_languages": [1] }),
            json!({ "subtitle_fix": "bazaar" }),
        ] {
            assert!(base.patched(&bad).is_err(), "{bad}");
        }
        let ok = base.patched(&json!({ "window_mode": "never_within", "window_days": 31, "window_utc_offset": -300 }));
        assert_eq!(ok.unwrap().window_mode, WindowMode::NeverWithin);
        let langs = base.patched(&json!({ "titles_languages": ["fr", "ko"] })).unwrap();
        assert_eq!(langs.titles_languages, ["fr", "ko"]);
    }

    #[test]
    fn each_kind_of_queue_action_follows_its_own_mode_or_the_main_one() {
        let base = InstanceSettings::default();
        // Old settings without the per-kind keys: the main mode decides every kind, as before.
        let old = InstanceSettings::from_db(r#"{"queue_mode": "propose"}"#);
        for r in
            ["better_download", "arr_upgrade", "episode_offset", "failed", "stalled", "unimportable", "not_upgrade"]
        {
            assert_eq!(old.queue_mode_for(r), QueueMode::Propose, "{r}");
        }
        assert!(!old.queue_auto_any());
        let mixed = old.patched(&json!({ "queue_mode_failed": "auto", "queue_mode_not_upgrade": "auto" })).unwrap();
        assert_eq!(mixed.queue_mode_for("failed"), QueueMode::Auto);
        assert_eq!(mixed.queue_mode_for("not_upgrade"), QueueMode::Auto);
        assert_eq!(mixed.queue_mode_for("better_download"), QueueMode::Propose);
        assert!(mixed.queue_auto_any());
        // Automatic overall, imports still asked about.
        let auto = base.patched(&json!({ "queue_mode": "auto", "queue_mode_import": "propose" })).unwrap();
        assert_eq!(auto.queue_mode_for("arr_upgrade"), QueueMode::Propose);
        assert_eq!(auto.queue_mode_for("stalled"), QueueMode::Auto);
        // Off is off for every kind, and a person's own request is never automatic.
        let off = mixed.patched(&json!({ "queue_mode": "off" })).unwrap();
        assert_eq!(off.queue_mode_for("failed"), QueueMode::Off);
        assert_eq!(auto.queue_mode_for("manual_remove"), QueueMode::Propose);
        assert!(base.patched(&json!({ "queue_mode_failed": "off" })).is_err());
        // A restore keeps the local modes.
        let mut restored = mixed.clone();
        restored.keep_queue_modes(&base);
        assert_eq!(restored.queue_mode_for("failed"), QueueMode::Off);
        assert_eq!(restored.queue_mode_failed, ReasonMode::Inherit);
    }

    #[test]
    fn titles_start_in_english_only() {
        assert_eq!(InstanceSettings::default().titles_languages, ["en"]);
    }

    #[test]
    fn from_db_falls_back() {
        assert_eq!(InstanceSettings::from_db("garbage"), InstanceSettings::default());
        assert_eq!(InstanceSettings::from_db(r#"{"max_attempts": 0}"#), InstanceSettings::default());
        assert_eq!(InstanceSettings::from_db(r#"{"max_attempts": 7}"#).max_attempts, 7);
    }
}
