//! AniList → TheTVDB mapping and its confidence (anime-discovery spec §5).
//! `combine` is pure; the service gathers the evidence.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// Manual, or ARM answered, or both offline lists agree: may be auto-added.
    Confirmed,
    /// One offline list only, or found through a prequel: auto-acts only on
    /// series that already exist in Sonarr.
    Inferred,
    /// Sources name different series: a human must pick one.
    Conflict,
    /// No source knows the show yet.
    Unmapped,
}

impl Confidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Inferred => "inferred",
            Self::Conflict => "conflict",
            Self::Unmapped => "unmapped",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "confirmed" => Self::Confirmed,
            "inferred" => Self::Inferred,
            "conflict" => Self::Conflict,
            _ => Self::Unmapped,
        }
    }
}

/// One source's answer: a TVDB series and, if known, the season.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Answer {
    pub tvdb_id: i64,
    pub season: Option<i64>,
}

impl Answer {
    /// Validate a raw answer: ids 1 – 2³¹−1, seasons 0 – 1000.
    pub fn new(tvdb_id: Option<i64>, season: Option<i64>) -> Option<Self> {
        let tvdb_id = super::model::opt_id(tvdb_id)?;
        Some(Self { tvdb_id, season: season.filter(|s| (0..=1000).contains(s)) })
    }
}

/// A prequel-walk hit: which AniList entry mapped, and to what.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PrequelAnswer {
    pub anilist_id: i64,
    pub tvdb_id: i64,
    pub season: Option<i64>,
}

/// Everything known about one candidate's mapping, per source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Evidence {
    pub manual: Option<Answer>,
    pub arm: Option<Answer>,
    pub kometa: Option<Answer>,
    pub fribb: Option<Answer>,
    /// The prequel the walk found, and its answer.
    pub prequel: Option<PrequelAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Mapping {
    pub tvdb_id: Option<i64>,
    pub season: Option<i64>,
    /// `manual`, `arm`, `kometa`, `fribb`, `prequel` or `none`.
    pub via: String,
    pub confidence: Confidence,
    pub evidence: Evidence,
}

impl Evidence {
    fn direct(&self) -> Vec<(&'static str, Answer)> {
        [("arm", self.arm), ("kometa", self.kometa), ("fribb", self.fribb)]
            .into_iter()
            .filter_map(|(n, a)| a.map(|a| (n, a)))
            .collect()
    }

    pub fn has_direct(&self) -> bool {
        self.manual.is_some() || !self.direct().is_empty()
    }
}

/// Resolution order: manual > direct sources (ARM, Kometa, Fribb) > prequel.
pub fn combine(evidence: Evidence) -> Mapping {
    let mapping = |tvdb_id, season, via: &str, confidence, evidence| Mapping {
        tvdb_id,
        season,
        via: via.to_owned(),
        confidence,
        evidence,
    };
    if let Some(m) = evidence.manual {
        return mapping(Some(m.tvdb_id), m.season, "manual", Confidence::Confirmed, evidence);
    }
    let direct = evidence.direct();
    if let Some(&(via, first)) = direct.first() {
        if direct.iter().any(|(_, a)| a.tvdb_id != first.tvdb_id) {
            return mapping(None, None, "conflict", Confidence::Conflict, evidence);
        }
        let mut seasons: Vec<i64> = direct.iter().filter_map(|(_, a)| a.season).collect();
        seasons.dedup();
        // Sources that disagree on the season leave it unknown.
        let season = match seasons.as_slice() {
            [s] => Some(*s),
            [first, rest @ ..] if rest.iter().all(|s| s == first) => Some(*first),
            _ => None,
        };
        let confirmed = evidence.arm.is_some() || (evidence.kometa.is_some() && evidence.fribb.is_some());
        let confidence = if confirmed { Confidence::Confirmed } else { Confidence::Inferred };
        return mapping(Some(first.tvdb_id), season, via, confidence, evidence);
    }
    if let Some(a) = evidence.prequel {
        // The franchise is known, the season is not.
        return mapping(Some(a.tvdb_id), None, "prequel", Confidence::Inferred, evidence);
    }
    mapping(None, None, "none", Confidence::Unmapped, evidence)
}

/// Limits of the prequel walk.
pub const WALK_MAX_HOPS: usize = 5;
pub const WALK_MAX_NODES: usize = 32;

#[cfg(test)]
mod tests {
    use super::*;

    fn a(tvdb: i64, season: Option<i64>) -> Option<Answer> {
        Some(Answer { tvdb_id: tvdb, season })
    }

    #[test]
    fn resolution_order_and_confidence() {
        let m = combine(Evidence { manual: a(7, Some(2)), arm: a(1, Some(1)), ..Default::default() });
        assert_eq!(
            (m.tvdb_id, m.season, m.via.as_str(), m.confidence),
            (Some(7), Some(2), "manual", Confidence::Confirmed)
        );

        let m = combine(Evidence { arm: a(424536, Some(3)), kometa: a(424536, Some(3)), ..Default::default() });
        assert_eq!(
            (m.tvdb_id, m.season, m.via.as_str(), m.confidence),
            (Some(424536), Some(3), "arm", Confidence::Confirmed)
        );

        // ARM alone is trusted.
        assert_eq!(combine(Evidence { arm: a(1, None), ..Default::default() }).confidence, Confidence::Confirmed);
        // One offline list alone is not; both agreeing is.
        let one = combine(Evidence { kometa: a(1, Some(1)), ..Default::default() });
        assert_eq!((one.via.as_str(), one.confidence), ("kometa", Confidence::Inferred));
        let both = combine(Evidence { kometa: a(1, Some(1)), fribb: a(1, Some(1)), ..Default::default() });
        assert_eq!(both.confidence, Confidence::Confirmed);

        // Disagreeing series → conflict; disagreeing seasons → season unknown.
        let c = combine(Evidence { arm: a(1, None), kometa: a(2, None), ..Default::default() });
        assert_eq!((c.tvdb_id, c.confidence), (None, Confidence::Conflict));
        let s = combine(Evidence { arm: a(1, Some(2)), fribb: a(1, Some(3)), ..Default::default() });
        assert_eq!((s.season, s.confidence), (None, Confidence::Confirmed));
        let s = combine(Evidence { arm: a(1, None), fribb: a(1, Some(3)), ..Default::default() });
        assert_eq!(s.season, Some(3));

        // Prequel walk: franchise known, season unknown.
        let p = combine(Evidence {
            prequel: Some(PrequelAnswer { anilist_id: 9, tvdb_id: 5, season: Some(2) }),
            ..Default::default()
        });
        assert_eq!(
            (p.tvdb_id, p.season, p.via.as_str(), p.confidence),
            (Some(5), None, "prequel", Confidence::Inferred)
        );

        let u = combine(Evidence::default());
        assert_eq!((u.tvdb_id, u.confidence), (None, Confidence::Unmapped));
    }

    #[test]
    fn answers_are_bounded() {
        assert_eq!(Answer::new(Some(0), Some(1)), None);
        assert_eq!(Answer::new(None, Some(1)), None);
        assert_eq!(Answer::new(Some(5), Some(-1)), Some(Answer { tvdb_id: 5, season: None }));
        assert_eq!(Answer::new(Some(5), Some(0)), Some(Answer { tvdb_id: 5, season: Some(0) }));
    }
}
