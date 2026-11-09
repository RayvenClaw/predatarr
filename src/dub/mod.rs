//! Which audio languages a title can be had in (docs/specs/dub-availability.md). No outside source
//! can say a dub does not exist, so this works from what predatarr sees itself: files on disk,
//! releases in the proxied feeds, and searches that worked and did not bring a language. The
//! hunt leaves out what cannot be upgraded; one release ends that.

mod service;

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use utoipa::ToSchema;

use crate::lang::Lang;
use crate::rules::{FileEvidence, TargetDef};
use crate::settings::{DubMode, InstanceSettings};

pub use service::Dubs;

/// The scope of a movie, or of a search or release that names no season.
pub const WHOLE_TITLE: i64 = -1;
/// The highest season number a scope can have.
pub const MAX_SEASON: i64 = 10_000;

/// Where a language stands for a scope, first match wins (spec §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DubState {
    /// A person said it exists.
    MarkedAvailable,
    /// A person said it does not.
    MarkedNone,
    /// A file of this season has the track.
    OnDisk,
    /// A release in this language came through the proxy.
    Seen,
    /// Enough searches worked, recently enough, and none brought it.
    NoneFound,
    /// Nothing is known yet: it is hunted.
    Unknown,
}

impl DubState {
    /// Whether a hunt for this language can only come back empty.
    pub fn out_of_reach(self) -> bool {
        matches!(self, Self::MarkedNone | Self::NoneFound)
    }
}

/// What makes evidence count, from the instance's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    pub mode: DubMode,
    pub search_days: i64,
    /// Seconds a "none found" lasts after the last search that counted; 0 = for ever.
    pub retry_after: i64,
    pub now: i64,
}

impl Rules {
    pub fn new(s: &InstanceSettings, now: i64) -> Self {
        Self {
            mode: s.dub_mode,
            search_days: i64::from(s.dub_search_days),
            retry_after: i64::from(s.dub_retry_after),
            now,
        }
    }
}

/// Searches that worked for one scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Searched {
    pub days: i64,
    pub last_at: i64,
}

/// Every release in a language seen for a scope was refused by the item's own profile (spec §4.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub profile: i64,
    /// The release filter's rule: `quality_not_allowed`, `below_min_format_score`, `not_an_upgrade`.
    pub rule: String,
    pub release: String,
    pub at: i64,
}

/// The evidence on an instance's titles, keyed by the title's *arr id: the movie's, or the series'.
#[derive(Debug, Default)]
pub struct Knowledge {
    pub seen: HashSet<(i64, i64, Lang)>,
    pub searched: HashMap<(i64, i64), Searched>,
    pub marks: HashMap<(i64, i64, Lang), bool>,
    pub disk: HashSet<(i64, i64, Lang)>,
    pub refused: HashMap<(i64, i64, Lang), Refusal>,
}

impl Knowledge {
    /// `lang`'s state for `season` of the title (spec §3).
    pub fn state(&self, title: i64, season: i64, lang: Lang, rules: &Rules) -> DubState {
        let mark = self.marks.get(&(title, season, lang)).or_else(|| self.marks.get(&(title, WHOLE_TITLE, lang)));
        match mark {
            Some(true) => return DubState::MarkedAvailable,
            Some(false) => return DubState::MarkedNone,
            None => {}
        }
        if self.disk.contains(&(title, season, lang)) {
            return DubState::OnDisk;
        }
        if self.seen.contains(&(title, season, lang)) || self.seen.contains(&(title, WHOLE_TITLE, lang)) {
            return DubState::Seen;
        }
        let settled = |s: i64| {
            self.searched.get(&(title, s)).is_some_and(|d| {
                d.days >= rules.search_days && (rules.retry_after == 0 || rules.now < d.last_at + rules.retry_after)
            })
        };
        if settled(season) || settled(WHOLE_TITLE) { DubState::NoneFound } else { DubState::Unknown }
    }

    /// Why `lang`, seen for this scope, is no use to an item on `profile`: the rule its profile
    /// refused every release in it with, while that still holds. Every scope it was seen under
    /// (the season's, the whole title's) must have been refused; a refusal runs out with
    /// `retry_after`, as a search does, and means nothing under another profile.
    pub fn refusal(&self, title: i64, season: i64, lang: Lang, profile: i64, rules: &Rules) -> Option<&str> {
        let scopes: &[i64] = if season == WHOLE_TITLE { &[WHOLE_TITLE] } else { &[season, WHOLE_TITLE] };
        let mut rule = None;
        for &s in scopes {
            if !self.seen.contains(&(title, s, lang)) {
                continue;
            }
            let r = self
                .refused
                .get(&(title, s, lang))
                .filter(|r| r.profile == profile && (rules.retry_after == 0 || rules.now < r.at + rules.retry_after))?;
            rule.get_or_insert(r.rule.as_str());
        }
        rule
    }

    /// Why no preferred alternative of `target` can be met for this scope although a language it
    /// asks for was seen: every such language was refused by the item's profile (spec §4.1). The
    /// first refusal's rule, or `None` when something is still within reach or nothing was
    /// refused (then [`Self::out_of_reach`] decides).
    pub fn refused_by_profile(
        &self,
        target: &TargetDef,
        original: Option<Lang>,
        file: Option<&FileEvidence>,
        scope: (i64, i64),
        profile: i64,
        rules: &Rules,
    ) -> Option<String> {
        if self.refused.is_empty() {
            return None;
        }
        let has = file.map(FileEvidence::audio_langs).unwrap_or_default();
        let reason: std::cell::RefCell<Option<String>> = std::cell::RefCell::default();
        let reachable = target.reachable(original, |l| {
            if has.contains(&l) {
                return true;
            }
            match self.state(scope.0, scope.1, l, rules) {
                DubState::Seen => match self.refusal(scope.0, scope.1, l, profile, rules) {
                    Some(r) => {
                        reason.borrow_mut().get_or_insert_with(|| r.to_owned());
                        false
                    }
                    None => true,
                },
                s => !s.out_of_reach(),
            }
        });
        if reachable { None } else { reason.into_inner() }
    }

    /// Whether no preferred alternative of `target` can be met for this scope. Languages the file
    /// already has and the original language are always within reach.
    pub fn out_of_reach(
        &self,
        target: &TargetDef,
        original: Option<Lang>,
        file: Option<&FileEvidence>,
        scope: (i64, i64),
        rules: &Rules,
    ) -> bool {
        let has = file.map(FileEvidence::audio_langs).unwrap_or_default();
        !target.reachable(original, |l| has.contains(&l) || !self.state(scope.0, scope.1, l, rules).out_of_reach())
    }
}

/// Whether a release name says it is dubbed without a language the *arr's parser can read:
/// `[Dual Audio]`, `Multi-Audio`, `Eng Dub`, `Dubbed`. Anime is released this way, and it means
/// English: more releases say so than name English.
pub fn names_a_dub(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    words.iter().any(|w| matches!(*w, "dub" | "dubs" | "dubbed" | "engdub" | "dualaudio"))
        || words.windows(2).any(|w| matches!(w, ["dual" | "multi", "audio"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang(c: &str) -> Lang {
        Lang::parse(c).unwrap()
    }

    const NOW: i64 = 1_000_000_000;

    fn rules() -> Rules {
        Rules { mode: DubMode::On, search_days: 3, retry_after: 100, now: NOW }
    }

    fn target(accept: serde_json::Value, until: Option<u8>) -> TargetDef {
        serde_json::from_value(serde_json::json!({ "name": "t", "accept": accept, "upgrade_until": until })).unwrap()
    }

    fn searched(days: i64, ago: i64) -> Searched {
        Searched { days, last_at: NOW - ago }
    }

    #[test]
    fn a_language_needs_days_of_searches_to_count_as_none_found() {
        let de = lang("de");
        let mut k = Knowledge::default();
        assert_eq!(k.state(1, 2, de, &rules()), DubState::Unknown);
        k.searched.insert((1, 2), searched(2, 0));
        assert_eq!(k.state(1, 2, de, &rules()), DubState::Unknown);
        k.searched.insert((1, 2), searched(3, 0));
        assert_eq!(k.state(1, 2, de, &rules()), DubState::NoneFound);
        // Other seasons and other titles know nothing of it.
        assert_eq!(k.state(1, 3, de, &rules()), DubState::Unknown);
        assert_eq!(k.state(9, 2, de, &rules()), DubState::Unknown);
    }

    #[test]
    fn none_found_runs_out_unless_it_lasts_for_ever() {
        let de = lang("de");
        let mut k = Knowledge::default();
        k.searched.insert((1, 2), searched(3, 100));
        assert_eq!(k.state(1, 2, de, &rules()), DubState::Unknown);
        assert_eq!(k.state(1, 2, de, &Rules { retry_after: 0, ..rules() }), DubState::NoneFound);
    }

    #[test]
    fn a_search_without_a_season_settles_every_season_that_saw_nothing() {
        let de = lang("de");
        let mut k = Knowledge::default();
        k.searched.insert((1, WHOLE_TITLE), searched(3, 0));
        assert_eq!(k.state(1, 2, de, &rules()), DubState::NoneFound);
        k.seen.insert((1, 2, de));
        assert_eq!(k.state(1, 2, de, &rules()), DubState::Seen);
        assert_eq!(k.state(1, 3, de, &rules()), DubState::NoneFound);
    }

    #[test]
    fn evidence_outranks_searches_and_people_outrank_evidence() {
        let de = lang("de");
        let mut k = Knowledge::default();
        k.searched.insert((1, 2), searched(9, 0));
        k.seen.insert((1, WHOLE_TITLE, de));
        assert_eq!(k.state(1, 2, de, &rules()), DubState::Seen);
        k.disk.insert((1, 2, de));
        assert_eq!(k.state(1, 2, de, &rules()), DubState::OnDisk);
        k.marks.insert((1, WHOLE_TITLE, de), false);
        assert_eq!(k.state(1, 2, de, &rules()), DubState::MarkedNone);
        // A season's mark beats the title's.
        k.marks.insert((1, 2, de), true);
        assert_eq!(k.state(1, 2, de, &rules()), DubState::MarkedAvailable);
        assert_eq!(k.state(1, 3, de, &rules()), DubState::MarkedNone);
    }

    #[test]
    fn german_on_disk_elsewhere_says_nothing_about_this_season() {
        let de = lang("de");
        let mut k = Knowledge::default();
        k.disk.insert((1, 1, de));
        k.searched.insert((1, 5), searched(3, 0));
        assert_eq!(k.state(1, 5, de, &rules()), DubState::NoneFound);
    }

    fn example_target() -> TargetDef {
        target(
            serde_json::json!([
                { "audio": { "all_of": ["deu", "eng"] } },
                { "audio": { "any_of": ["deu"] } },
                { "audio": { "any_of": ["eng"] } },
                { "audio": { "any_of": ["$original"] }, "subtitles": { "any_of": ["deu", "eng"] } },
            ]),
            Some(3),
        )
    }

    #[test]
    fn every_preferred_alternative_must_be_out_of_reach() {
        let t = example_target();
        let (de, en, ja) = (lang("de"), lang("en"), lang("ja"));
        let mut k = Knowledge::default();
        let file = FileEvidence { audio: Some(crate::lang::parse_track_list("jpn")), ..Default::default() };
        let out = |k: &Knowledge| k.out_of_reach(&t, Some(ja), Some(&file), (1, 1), &rules());
        // Nothing known: hunted.
        assert!(!out(&k));
        // No German, English unknown: still hunted for English.
        k.marks.insert((1, 1, de), false);
        assert!(!out(&k));
        // English is seen: hunted for it.
        k.seen.insert((1, 1, en));
        assert!(!out(&k));
        // Neither exists.
        k.seen.clear();
        k.marks.insert((1, 1, en), false);
        assert!(out(&k));
    }

    #[test]
    fn a_later_alternative_that_is_not_preferred_keeps_nothing_in_the_hunt() {
        // Only the first two alternatives are hunted for: English does not help.
        let mut t = example_target();
        t.upgrade_until = Some(2);
        let (de, en) = (lang("de"), lang("en"));
        let mut k = Knowledge::default();
        k.searched.insert((1, 1), searched(3, 0));
        k.seen.insert((1, 1, en));
        let file = FileEvidence { audio: Some(crate::lang::parse_track_list("eng")), ..Default::default() };
        assert!(k.out_of_reach(&t, Some(en), Some(&file), (1, 1), &rules()));
        k.seen.insert((1, 1, de));
        assert!(!k.out_of_reach(&t, Some(en), Some(&file), (1, 1), &rules()));
    }

    #[test]
    fn all_of_needs_every_language_and_the_file_counts() {
        let t = target(serde_json::json!([{ "audio": { "all_of": ["deu", "eng"] } }]), None);
        let de = lang("de");
        let mut k = Knowledge::default();
        k.marks.insert((1, 1, lang("en")), false);
        assert!(k.out_of_reach(&t, None, None, (1, 1), &rules()));
        // The file has the English nothing else proves.
        let file = FileEvidence { audio: Some(crate::lang::parse_track_list("eng")), ..Default::default() };
        assert!(!k.out_of_reach(&t, None, Some(&file), (1, 1), &rules()));
        k.marks.insert((1, 1, de), false);
        assert!(k.out_of_reach(&t, None, Some(&file), (1, 1), &rules()));
    }

    #[test]
    fn the_original_language_and_subtitle_alternatives_are_always_within_reach() {
        let original = target(serde_json::json!([{ "audio": { "any_of": ["$original"] } }]), None);
        let subs = target(serde_json::json!([{ "subtitles": { "any_of": ["deu"] } }]), None);
        let mut k = Knowledge::default();
        k.searched.insert((1, 1), searched(3, 0));
        assert!(!k.out_of_reach(&original, Some(lang("ja")), None, (1, 1), &rules()));
        assert!(!k.out_of_reach(&original, None, None, (1, 1), &rules()));
        assert!(!k.out_of_reach(&subs, None, None, (1, 1), &rules()));
    }

    #[test]
    fn a_dub_is_read_from_the_name() {
        for title in [
            "[Group] Show - 04 (1080p) [Dual Audio]",
            "Show.S01.1080p.BluRay.DUAL-AUDIO.x265",
            "[Prof] Show S2 (1080p x265 HEVC 10bit AAC 5.1 Eng Dub)",
            "[Yameii] Show - 12 [English Dub] [WEB-DL 1080p]",
            "[Erai-raws] Show - 01 [1080p][Multi-Audio]",
            "Show.S01E01.DUBBED.1080p.WEB.x264",
        ] {
            assert!(names_a_dub(title), "{title}");
        }
        for title in [
            "Show.S01E01.German.DL.1080p.WEB.x264",
            "Dubai.Tales.S01E01.1080p.WEB.x264",
            "[Group] Show - 04 [Multiple Subtitle]",
            "Show.S01E01.Dual.Survival.1080p.WEB.x264",
        ] {
            assert!(!names_a_dub(title), "{title}");
        }
    }
}
