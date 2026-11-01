//! Global discovery settings (anime-discovery spec §7.1). Durations are
//! whole seconds, as in `crate::settings`.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

const HOUR: u32 = 3600;
const DAY: u32 = 86_400;
/// Settings that are gone, still named by older config backups.
const RETIRED: [&str; 3] = ["source_failover_after", "kitsu_fallback", "jikan_fallback"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct DiscoverySettings {
    /// Run on a schedule. "Run now" works either way.
    pub discovery_enabled: bool,
    /// Seconds between runs (21 600 – 604 800).
    pub fetch_interval: u32,
    /// Broadcast quarters to look ahead (0 – 4; 0 = the current quarter only).
    pub seasons_ahead: u32,
    /// Days back from today a start date may lie (0 – 60).
    pub lookback_days: u32,
    /// AniList pages of 50 per run (1 – 100).
    pub max_pages: u32,
    /// AniList requests per minute (1 – 30; the API currently allows 30).
    pub anilist_rpm: u32,
    /// Seconds between id-list downloads (86 400 – 2 592 000).
    pub mapping_list_refresh: u32,
    /// Days after the start date an unmapped show stops being retried (1 – 365).
    pub unmapped_give_up_days: u32,
    /// Automatic additions per run (0 – 100; 0 disables auto-add).
    pub max_adds_per_run: u32,
    /// Sonarr writes per 24 h, approvals included (1 – 500).
    pub max_adds_per_day: u32,
}

impl Default for DiscoverySettings {
    fn default() -> Self {
        Self {
            discovery_enabled: false,
            fetch_interval: 12 * HOUR,
            seasons_ahead: 1,
            lookback_days: 14,
            max_pages: 20,
            anilist_rpm: 20,
            mapping_list_refresh: 7 * DAY,
            unmapped_give_up_days: 30,
            max_adds_per_run: 10,
            max_adds_per_day: 25,
        }
    }
}

fn range(value: u32, lo: u32, hi: u32, msg: &'static str) -> Result<(), &'static str> {
    if (lo..=hi).contains(&value) { Ok(()) } else { Err(msg) }
}

impl DiscoverySettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        range(self.fetch_interval, 6 * HOUR, 7 * DAY, "fetch_interval must be 6 h – 7 d.")?;
        range(self.seasons_ahead, 0, 4, "seasons_ahead must be 0 – 4.")?;
        range(self.lookback_days, 0, 60, "lookback_days must be 0 – 60.")?;
        range(self.max_pages, 1, 100, "max_pages must be 1 – 100.")?;
        range(self.anilist_rpm, 1, 30, "anilist_rpm must be 1 – 30.")?;
        range(self.mapping_list_refresh, DAY, 30 * DAY, "mapping_list_refresh must be 1 d – 30 d.")?;
        range(self.unmapped_give_up_days, 1, 365, "unmapped_give_up_days must be 1 – 365.")?;
        range(self.max_adds_per_run, 0, 100, "max_adds_per_run must be 0 – 100.")?;
        range(self.max_adds_per_day, 1, 500, "max_adds_per_day must be 1 – 500.")?;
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

    /// An older backup's settings without the ones that are gone, which [`Self::patched`] refuses.
    pub fn without_retired(backup: &serde_json::Value) -> serde_json::Value {
        let mut kept = backup.clone();
        if let Some(obj) = kept.as_object_mut() {
            RETIRED.iter().for_each(|k| drop(obj.remove(*k)));
        }
        kept
    }

    /// Stored settings; defaults if absent or somehow invalid.
    pub fn from_db(json: Option<&str>) -> Self {
        json.and_then(|j| serde_json::from_str::<Self>(j).ok()).filter(|s| s.validate().is_ok()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_validate_and_patches_are_checked() {
        let d = DiscoverySettings::default();
        assert!(d.validate().is_ok());
        assert!(!d.discovery_enabled);
        let p = d.patched(&json!({ "discovery_enabled": true, "max_adds_per_run": 0 })).unwrap();
        assert!(p.discovery_enabled);
        assert_eq!(p.max_adds_per_run, 0);
        for bad in [
            json!({ "anilist_rpm": 31 }),
            json!({ "fetch_interval": 3600 }),
            json!({ "max_adds_per_day": 0 }),
            json!({ "seasons_ahead": 5 }),
            json!({ "nope": 1 }),
            json!({ "discovery_enabled": "yes" }),
            json!([1]),
        ] {
            assert!(d.patched(&bad).is_err(), "{bad}");
        }
        assert_eq!(DiscoverySettings::from_db(Some("{\"anilist_rpm\": 99}")), d);
        assert_eq!(DiscoverySettings::from_db(None), d);
    }

    #[test]
    fn only_older_backups_may_name_the_retired_settings() {
        let d = DiscoverySettings::default();
        let old =
            json!({ "kitsu_fallback": true, "jikan_fallback": false, "source_failover_after": 86_400, "max_pages": 7 });
        assert!(d.patched(&old).is_err());
        assert_eq!(d.patched(&DiscoverySettings::without_retired(&old)).unwrap().max_pages, 7);
    }
}
