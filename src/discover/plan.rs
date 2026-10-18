//! What to do in Sonarr for a matched, mapped candidate (spec §6.1) and the
//! decision state machine (§6.4). Pure: the library snapshot is an input.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::mapping::{Confidence, Mapping};
use super::model::{Candidate, Source};
use super::rules::Action;

/// The parts of one Sonarr series the planner needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibSeries {
    pub id: i64,
    pub tvdb_id: i64,
    pub title: String,
    pub monitored: bool,
    /// Sonarr `monitorNewItems`: `all` or `none`.
    pub monitor_new_items: String,
    pub series_type: String,
    /// `(season number, monitored)`.
    pub seasons: Vec<(i64, bool)>,
}

/// A snapshot of one Sonarr instance: series by TVDB id, plus the TVDB ids
/// on its import-list exclusion list.
#[derive(Debug, Clone, Default)]
pub struct Library {
    pub series: HashMap<i64, LibSeries>,
    pub excluded: HashSet<i64>,
}

impl Library {
    pub fn has(&self, tvdb_id: i64) -> bool {
        self.series.contains_key(&tvdb_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Plan {
    /// Add the series to Sonarr as `anime`.
    AddSeries { tvdb_id: i64 },
    /// Set one season of an existing series to monitored.
    MonitorSeason { series_id: i64, tvdb_id: i64, season: i64 },
    /// Set `monitorNewItems: all` on an existing series (season not on TVDB yet).
    EnsureNewItems { series_id: i64, tvdb_id: i64 },
}

impl Plan {
    pub fn tvdb_id(&self) -> i64 {
        match self {
            Self::AddSeries { tvdb_id }
            | Self::MonitorSeason { tvdb_id, .. }
            | Self::EnsureNewItems { tvdb_id, .. } => *tvdb_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Act(Plan),
    Skip(&'static str),
}

/// Spec §6.1. Warnings never block: they're shown with the decision.
pub fn resolve(tvdb_id: i64, season: Option<i64>, lib: &Library) -> (Resolution, Vec<&'static str>) {
    if lib.excluded.contains(&tvdb_id) {
        return (Resolution::Skip("excluded_in_sonarr"), vec![]);
    }
    let Some(s) = lib.series.get(&tvdb_id) else {
        return (Resolution::Act(Plan::AddSeries { tvdb_id }), vec![]);
    };
    let warnings = if s.series_type.eq_ignore_ascii_case("anime") { vec![] } else { vec!["series_type_mismatch"] };
    if !s.monitored {
        return (Resolution::Skip("unmonitored_in_sonarr"), warnings);
    }
    let known = season.and_then(|n| s.seasons.iter().find(|(num, _)| *num == n));
    let res = match known {
        Some((_, true)) => Resolution::Skip("already_monitored"),
        Some((n, false)) => Resolution::Act(Plan::MonitorSeason { series_id: s.id, tvdb_id, season: *n }),
        None if s.monitor_new_items.eq_ignore_ascii_case("all") => Resolution::Skip("already_monitored"),
        None => Resolution::Act(Plan::EnsureNewItems { series_id: s.id, tvdb_id }),
    };
    (res, warnings)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Not decided yet (new, reset, or Sonarr was unavailable).
    Pending,
    FilteredOut,
    Unmapped,
    Expired,
    Skipped,
    Proposed,
    Approved,
    Adding,
    Added,
    SeasonMonitored,
    Rejected,
    Failed,
}

impl State {
    pub const ALL: [Self; 12] = [
        Self::Pending,
        Self::FilteredOut,
        Self::Unmapped,
        Self::Expired,
        Self::Skipped,
        Self::Proposed,
        Self::Approved,
        Self::Adding,
        Self::Added,
        Self::SeasonMonitored,
        Self::Rejected,
        Self::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::FilteredOut => "filtered_out",
            Self::Unmapped => "unmapped",
            Self::Expired => "expired",
            Self::Skipped => "skipped",
            Self::Proposed => "proposed",
            Self::Approved => "approved",
            Self::Adding => "adding",
            Self::Added => "added",
            Self::SeasonMonitored => "season_monitored",
            Self::Rejected => "rejected",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|st| st.as_str() == s)
    }

    /// States a run never recomputes: a human or a Sonarr write owns them.
    pub fn is_sticky(self) -> bool {
        matches!(
            self,
            Self::Approved | Self::Adding | Self::Added | Self::SeasonMonitored | Self::Rejected | Self::Failed
        )
    }
}

/// The outcome of deciding one candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub state: State,
    pub reason: Option<String>,
    pub plan: Option<Plan>,
    pub warnings: Vec<&'static str>,
    /// The owning rule says `add` and the confidence allows acting without a human.
    pub auto: bool,
}

impl Decision {
    fn new(state: State, reason: Option<&str>) -> Self {
        Self { state, reason: reason.map(str::to_owned), plan: None, warnings: vec![], auto: false }
    }
}

/// Decide a candidate that matched a rule (spec §5.2, §6).
pub fn decide(c: &Candidate, action: Action, mapping: &Mapping, lib: &Library, expired: bool) -> Decision {
    match mapping.confidence {
        Confidence::Unmapped if expired => return Decision::new(State::Expired, None),
        Confidence::Unmapped => return Decision::new(State::Unmapped, None),
        // A human must pick the series: proposal without a plan.
        Confidence::Conflict => return Decision::new(State::Proposed, Some("conflict")),
        Confidence::Confirmed | Confidence::Inferred => {}
    }
    let Some(tvdb_id) = mapping.tvdb_id else { return Decision::new(State::Unmapped, None) };
    let (res, warnings) = resolve(tvdb_id, mapping.season, lib);
    match res {
        Resolution::Skip(reason) => Decision { warnings, ..Decision::new(State::Skipped, Some(reason)) },
        Resolution::Act(plan) => {
            let trusted = match mapping.confidence {
                Confidence::Confirmed => true,
                // A prequel-inferred franchise may only touch a series that exists.
                Confidence::Inferred => !matches!(plan, Plan::AddSeries { .. }),
                _ => false,
            };
            // Fallback sources lack the data rules filter on: always a human call.
            let auto = action == Action::Add && trusted && c.source == Source::Anilist;
            Decision { state: State::Proposed, reason: None, plan: Some(plan), warnings, auto }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discover::mapping::{Answer, Evidence, PrequelAnswer, combine};
    use crate::discover::rules::tests::candidate;

    fn lib() -> Library {
        let series = |id, tvdb, monitored: bool, new_items: &str, ty: &str, seasons: Vec<(i64, bool)>| LibSeries {
            id,
            tvdb_id: tvdb,
            title: format!("Series {id}"),
            monitored,
            monitor_new_items: new_items.into(),
            series_type: ty.into(),
            seasons,
        };
        let mut l = Library::default();
        for s in [
            series(1, 424536, true, "none", "anime", vec![(1, true), (2, true), (3, false)]),
            series(2, 500001, false, "all", "anime", vec![(1, true)]),
            series(3, 500002, true, "none", "standard", vec![(1, true)]),
            series(4, 500003, true, "all", "anime", vec![(1, true)]),
        ] {
            l.series.insert(s.tvdb_id, s);
        }
        l.excluded.insert(400003);
        l
    }

    fn mapped(tvdb: i64, season: Option<i64>) -> Mapping {
        combine(Evidence { arm: Some(Answer { tvdb_id: tvdb, season }), ..Default::default() })
    }

    #[test]
    fn resolve_table() {
        let l = lib();
        let cases: Vec<(i64, Option<i64>, Resolution, Vec<&str>)> = vec![
            (999, Some(1), Resolution::Act(Plan::AddSeries { tvdb_id: 999 }), vec![]),
            (400003, None, Resolution::Skip("excluded_in_sonarr"), vec![]),
            (500001, Some(2), Resolution::Skip("unmonitored_in_sonarr"), vec![]),
            (424536, Some(2), Resolution::Skip("already_monitored"), vec![]),
            (
                424536,
                Some(3),
                Resolution::Act(Plan::MonitorSeason { series_id: 1, tvdb_id: 424536, season: 3 }),
                vec![],
            ),
            // Season 4 isn't on TVDB yet; season unknown behaves the same.
            (424536, Some(4), Resolution::Act(Plan::EnsureNewItems { series_id: 1, tvdb_id: 424536 }), vec![]),
            (424536, None, Resolution::Act(Plan::EnsureNewItems { series_id: 1, tvdb_id: 424536 }), vec![]),
            (500003, None, Resolution::Skip("already_monitored"), vec![]),
            (
                500002,
                Some(2),
                Resolution::Act(Plan::EnsureNewItems { series_id: 3, tvdb_id: 500002 }),
                vec!["series_type_mismatch"],
            ),
        ];
        for (tvdb, season, want, warn) in cases {
            assert_eq!(resolve(tvdb, season, &l), (want, warn), "tvdb {tvdb} season {season:?}");
        }
    }

    #[test]
    fn decide_gates_auto_add() {
        let l = lib();
        let c = candidate(1);
        let d = decide(&c, Action::Add, &mapped(999, Some(1)), &l, false);
        assert_eq!((d.state, d.auto), (State::Proposed, true));
        assert_eq!(d.plan, Some(Plan::AddSeries { tvdb_id: 999 }));
        assert!(!decide(&c, Action::Propose, &mapped(999, Some(1)), &l, false).auto);

        // Inferred via prequel: existing series yes, new series no.
        let via_prequel = |tvdb| {
            combine(Evidence {
                prequel: Some(PrequelAnswer { anilist_id: 7, tvdb_id: tvdb, season: Some(2) }),
                ..Default::default()
            })
        };
        let d = decide(&c, Action::Add, &via_prequel(424536), &l, false);
        assert_eq!(
            (d.state, d.auto, d.plan.clone()),
            (State::Proposed, true, Some(Plan::EnsureNewItems { series_id: 1, tvdb_id: 424536 }))
        );
        let d = decide(&c, Action::Add, &via_prequel(999), &l, false);
        assert_eq!((d.state, d.auto), (State::Proposed, false));

        // Conflicts, unmapped, expiry, skips.
        let conflict = combine(Evidence {
            arm: Some(Answer { tvdb_id: 1, season: None }),
            kometa: Some(Answer { tvdb_id: 2, season: None }),
            ..Default::default()
        });
        let d = decide(&c, Action::Add, &conflict, &l, false);
        assert_eq!((d.state, d.reason.as_deref(), d.plan, d.auto), (State::Proposed, Some("conflict"), None, false));
        let none = combine(Evidence::default());
        assert_eq!(decide(&c, Action::Add, &none, &l, false).state, State::Unmapped);
        assert_eq!(decide(&c, Action::Add, &none, &l, true).state, State::Expired);
        let d = decide(&c, Action::Add, &mapped(400003, None), &l, false);
        assert_eq!((d.state, d.reason.as_deref()), (State::Skipped, Some("excluded_in_sonarr")));

        // Kitsu/Jikan candidates are never auto-added.
        let mut k = candidate(2);
        k.source = Source::Kitsu;
        assert!(!decide(&k, Action::Add, &mapped(999, None), &l, false).auto);
    }

    #[test]
    fn states_round_trip() {
        for s in State::ALL {
            assert_eq!(State::parse(s.as_str()), Some(s));
            assert_eq!(serde_json::to_value(s).unwrap(), s.as_str());
        }
        assert!(State::Rejected.is_sticky() && !State::Proposed.is_sticky());
    }
}
