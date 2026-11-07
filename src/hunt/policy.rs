//! Hunt policy per target (SPEC §5.7): which violation kinds the hunt searches for and how a
//! subtitle finding is fixed, set on a target over the instance's settings. A target that sets
//! nothing uses the instance's values, so one instance can hunt anime's subtitles only through
//! Bazarr and its movies in full.

use std::collections::HashMap;

use sqlx::SqlitePool;

use crate::db::hunts::Candidate;
use crate::rules::{HuntOverrides, TargetDef, kinds};
use crate::settings::{InstanceSettings, SubtitleFix};

/// The targets' overrides, read once per cycle.
#[derive(Debug, Default)]
pub struct TargetPolicies {
    by_target: HashMap<i64, HuntOverrides>,
    /// The instance has a Bazarr connection (an override to `bazarr` needs one).
    bazarr: bool,
}

/// An item's hunt settings: the instance's, with its target's overrides laid over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effective {
    pub hunt_missing: bool,
    pub hunt_quality: bool,
    pub hunt_audio: bool,
    pub subtitle_fix: SubtitleFix,
}

impl TargetPolicies {
    pub async fn load(db: &SqlitePool, instance_id: i64) -> Result<Self, sqlx::Error> {
        let mut by_target = HashMap::new();
        for t in crate::db::library::list_targets(db).await? {
            if !t.definition_json.contains("\"hunt\"") {
                continue;
            }
            if let Ok(def) = serde_json::from_str::<TargetDef>(&t.definition_json)
                && let Some(h) = def.hunt.filter(|h| !h.is_empty())
            {
                by_target.insert(t.id, h);
            }
        }
        // Only asked when a target wants Bazarr: the lookup is a primary-key read.
        let wants_bazarr = by_target.values().any(|h| h.subtitle_fix == Some(SubtitleFix::Bazarr));
        let bazarr = wants_bazarr && crate::db::bazarr::get(db, instance_id).await?.is_some();
        Ok(Self { by_target, bazarr })
    }

    #[cfg(test)]
    pub fn of(by_target: HashMap<i64, HuntOverrides>, bazarr: bool) -> Self {
        Self { by_target, bazarr }
    }

    pub fn effective(&self, target: Option<i64>, s: &InstanceSettings) -> Effective {
        let o = target.and_then(|t| self.by_target.get(&t));
        let fix = match o.and_then(|o| o.subtitle_fix) {
            // Without a connection Bazarr cannot be asked: the instance's way stays.
            Some(SubtitleFix::Bazarr) if !self.bazarr => s.subtitle_fix,
            Some(f) => f,
            None => s.subtitle_fix,
        };
        Effective {
            hunt_missing: o.and_then(|o| o.hunt_missing).unwrap_or(s.hunt_missing),
            hunt_quality: o.and_then(|o| o.hunt_quality).unwrap_or(s.hunt_quality),
            hunt_audio: o.and_then(|o| o.hunt_audio).unwrap_or(s.hunt_audio),
            subtitle_fix: fix,
        }
    }

    /// The violation kinds the cycle searches for items judged against `target`.
    pub fn hunted_kinds(&self, target: Option<i64>, s: &InstanceSettings) -> u8 {
        let e = self.effective(target, s);
        let on = |enabled: bool, kind: u8| if enabled { kind } else { 0 };
        on(e.hunt_missing, kinds::MISSING)
            | on(e.hunt_quality, kinds::QUALITY)
            | on(e.hunt_audio, kinds::AUDIO)
            | on(e.subtitle_fix == SubtitleFix::Search, kinds::SUBTITLE)
    }

    /// Every kind the cycle searches for some item of the instance: its own and each target's.
    pub fn any_hunted_kinds(&self, s: &InstanceSettings) -> u8 {
        self.by_target.keys().fold(self.hunted_kinds(None, s), |all, t| all | self.hunted_kinds(Some(*t), s))
    }

    pub fn kind_enabled(&self, c: &Candidate, s: &InstanceSettings) -> bool {
        c.kinds as u8 & self.hunted_kinds(c.target_id, s) != 0
    }

    /// Subtitle findings of this item go to Bazarr.
    pub fn via_bazarr(&self, target: Option<i64>, s: &InstanceSettings) -> bool {
        self.effective(target, s).subtitle_fix == SubtitleFix::Bazarr
    }

    /// Whether any item can go to Bazarr: the instance does, or a target does.
    pub fn uses_bazarr(&self, s: &InstanceSettings) -> bool {
        s.subtitle_fix == SubtitleFix::Bazarr || self.bazarr && !self.by_target.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policies(bazarr: bool) -> TargetPolicies {
        let anime =
            HuntOverrides { subtitle_fix: Some(SubtitleFix::Bazarr), hunt_quality: Some(false), ..Default::default() };
        let movies = HuntOverrides { subtitle_fix: Some(SubtitleFix::Search), ..Default::default() };
        TargetPolicies::of(HashMap::from([(1, anime), (2, movies)]), bazarr)
    }

    #[test]
    fn a_target_overrides_only_what_it_sets() {
        let s = InstanceSettings::default();
        let p = policies(true);
        // The instance reports subtitles and hunts missing, quality and audio.
        assert_eq!(p.hunted_kinds(None, &s), kinds::MISSING | kinds::QUALITY | kinds::AUDIO);
        assert_eq!(p.hunted_kinds(Some(99), &s), p.hunted_kinds(None, &s), "a target without overrides");
        // Anime: no quality hunt, subtitles through Bazarr (not searched).
        assert_eq!(p.hunted_kinds(Some(1), &s), kinds::MISSING | kinds::AUDIO);
        assert!(p.via_bazarr(Some(1), &s) && !p.via_bazarr(Some(2), &s) && !p.via_bazarr(None, &s));
        // Movies: a full hunt, subtitles included.
        assert_eq!(p.hunted_kinds(Some(2), &s), kinds::MISSING | kinds::QUALITY | kinds::AUDIO | kinds::SUBTITLE);
        assert!(p.uses_bazarr(&s));
    }

    #[test]
    fn every_kind_some_target_hunts_counts() {
        let s = InstanceSettings::default();
        // Movies add subtitles to what the instance hunts; anime's quality-off takes nothing away.
        let all = kinds::MISSING | kinds::QUALITY | kinds::AUDIO | kinds::SUBTITLE;
        assert_eq!(policies(true).any_hunted_kinds(&s), all);
        assert_eq!(TargetPolicies::default().any_hunted_kinds(&s), kinds::MISSING | kinds::QUALITY | kinds::AUDIO);
    }

    #[test]
    fn bazarr_needs_a_connection_and_the_instance_value_is_the_default() {
        let s = InstanceSettings::default();
        let p = policies(false);
        assert!(!p.via_bazarr(Some(1), &s), "no connection: the instance's way (report) stays");
        assert!(!p.uses_bazarr(&s));
        let via_bazarr = InstanceSettings { subtitle_fix: SubtitleFix::Bazarr, ..InstanceSettings::default() };
        assert!(p.via_bazarr(None, &via_bazarr));
        // A target may turn the instance's Bazarr off for its items.
        let off = HuntOverrides { subtitle_fix: Some(SubtitleFix::Report), ..Default::default() };
        let p = TargetPolicies::of(HashMap::from([(3, off)]), true);
        assert!(!p.via_bazarr(Some(3), &via_bazarr) && p.via_bazarr(Some(4), &via_bazarr));
    }
}
