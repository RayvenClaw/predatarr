//! Per-instance settings (SPEC §5.5). Durations are whole seconds.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

const MIN: u32 = 60;
const HOUR: u32 = 3600;
const DAY: u32 = 86_400;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFix {
    /// List subtitle findings but never search for them.
    #[default]
    Report,
    /// Search (re-downloads the whole file).
    Search,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct InstanceSettings {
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
    /// Seconds an item waits after a search (3 600 – 31 536 000).
    pub item_cooldown: u32,
    pub max_attempts: u32,
    /// Seconds before an exhausted item is retried (0 = never).
    pub exhausted_retry_after: u32,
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
    pub queue_mode: QueueMode,
    /// Import finished downloads the *arr would not, when they are verifiably better.
    pub queue_import: bool,
    /// Remove downloads the download client reports as failed.
    pub queue_remove_failed: bool,
    /// Remove downloads that made no progress for `queue_stalled_after`.
    pub queue_remove_stalled: bool,
    /// Remove finished downloads the *arr won't import and that are not better.
    pub queue_remove_unimportable: bool,
    /// Seconds without progress before a download counts as stalled (3 600 – 2 592 000).
    pub queue_stalled_after: u32,
    /// Seconds a finished download waits for the *arr to import it before
    /// predatarr steps in (3 600 – 2 592 000).
    pub queue_blocked_after: u32,
    /// Blocklist the release when removing it, so it isn't grabbed again.
    pub queue_blocklist: bool,
    /// Also remove the download (and its data) from the download client.
    pub queue_remove_from_client: bool,
    /// Imports and removals per 24 hours in `auto` mode (1 – 1 000).
    pub queue_daily_actions: u32,
}

impl Default for InstanceSettings {
    fn default() -> Self {
        Self {
            cycle_interval: 15 * MIN,
            full_sync_interval: DAY,
            batch_missing: 5,
            batch_upgrade: 5,
            hourly_search_cap: 20,
            daily_search_cap: 200,
            daily_upgrade_cap: 50,
            max_queue: 10,
            item_cooldown: 7 * DAY,
            max_attempts: 3,
            exhausted_retry_after: 30 * DAY,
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
            queue_mode: QueueMode::Off,
            queue_import: true,
            queue_remove_failed: true,
            queue_remove_stalled: true,
            queue_remove_unimportable: false,
            queue_stalled_after: DAY,
            queue_blocked_after: 6 * HOUR,
            queue_blocklist: true,
            queue_remove_from_client: true,
            queue_daily_actions: 25,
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
        range(self.item_cooldown, HOUR, 365 * DAY, "item_cooldown must be 1 h – 365 d.")?;
        range(self.max_attempts, 1, 20, "max_attempts must be 1 – 20.")?;
        range(self.exhausted_retry_after, 0, 365 * DAY, "exhausted_retry_after must be 0 – 365 d.")?;
        range(self.import_timeout, HOUR, 30 * DAY, "import_timeout must be 1 h – 30 d.")?;
        if !(0.1..=1.0).contains(&self.season_pack_threshold) {
            return Err("season_pack_threshold must be 0.1 – 1.0.");
        }
        range(self.http_concurrency, 1, 16, "http_concurrency must be 1 – 16.")?;
        range(self.queue_stalled_after, HOUR, 30 * DAY, "queue_stalled_after must be 1 h – 30 d.")?;
        range(self.queue_blocked_after, HOUR, 30 * DAY, "queue_blocked_after must be 1 h – 30 d.")?;
        range(self.queue_daily_actions, 1, 1000, "queue_daily_actions must be 1 – 1 000.")?;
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
            json!({ "item_cooldown": 3599 }),
            json!({ "max_attempts": 0 }),
            json!({ "max_attempts": 21 }),
            json!({ "exhausted_retry_after": 365 * 86_400 + 1 }),
            json!({ "import_timeout": 30 * 86_400 + 1 }),
            json!({ "season_pack_threshold": 0.05 }),
            json!({ "season_pack_threshold": 1.5 }),
            json!({ "http_concurrency": 17 }),
            json!({ "queue_stalled_after": 3599 }),
            json!({ "queue_blocked_after": 30 * 86_400 + 1 }),
            json!({ "queue_daily_actions": 0 }),
            json!({ "queue_daily_actions": 1001 }),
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
    fn from_db_falls_back() {
        assert_eq!(InstanceSettings::from_db("garbage"), InstanceSettings::default());
        assert_eq!(InstanceSettings::from_db(r#"{"max_attempts": 0}"#), InstanceSettings::default());
        assert_eq!(InstanceSettings::from_db(r#"{"max_attempts": 7}"#).max_attempts, 7);
    }
}
