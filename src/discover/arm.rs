//! ARM (anime relations mapper, arm.haglund.dev): AniList/Kitsu/MAL id →
//! TheTVDB series and season, and for movies the TMDB movie (spec §3.2).

use reqwest::Method;
use serde_json::{Value, json};

use super::mapping::Answer;
use super::model;
use super::net::{self, ARM_CAP, Endpoints, Pacer, REQUEST_TIMEOUT, SourceError, int};
use crate::arr::HttpClient;

pub const BATCH: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdKind {
    Anilist,
    Kitsu,
    Myanimelist,
}

impl IdKind {
    fn key(self) -> &'static str {
        match self {
            Self::Anilist => "anilist",
            Self::Kitsu => "kitsu",
            Self::Myanimelist => "myanimelist",
        }
    }
}

/// The fields of an ARM entry predatarr uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArmEntry {
    pub anilist: Option<i64>,
    pub myanimelist: Option<i64>,
    pub kitsu: Option<i64>,
    pub tvdb: Option<Answer>,
    /// TMDB movie id. ARM's `themoviedb` is a TV id for shows, so it is kept
    /// only for entries whose `media` is `MOVIE`.
    pub tmdb_movie: Option<i64>,
}

pub struct Arm<'a> {
    http: &'a HttpClient,
    endpoints: &'a Endpoints,
    pacer: Pacer,
}

impl<'a> Arm<'a> {
    pub fn new(http: &'a HttpClient, endpoints: &'a Endpoints) -> Self {
        // No documented limit: one request per second.
        Self { http, endpoints, pacer: Pacer::per_minute(60, endpoints.pace) }
    }

    /// Look up `ids` (in batches of 50). The result has one slot per id, in
    /// order; `None` where ARM knows nothing.
    pub async fn lookup(&self, kind: IdKind, ids: &[i64]) -> Result<Vec<Option<ArmEntry>>, SourceError> {
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(BATCH) {
            let body: Value = chunk.iter().map(|id| json!({ kind.key(): id })).collect();
            self.pacer.wait().await;
            let resp = net::with_retries(self.endpoints.pace, || {
                net::send(
                    self.http,
                    Method::POST,
                    self.endpoints.arm.clone(),
                    Some(&body),
                    None,
                    ARM_CAP,
                    REQUEST_TIMEOUT,
                )
            })
            .await?;
            out.extend(parse(&resp.body, chunk.len())?);
        }
        Ok(out)
    }
}

/// An array with exactly one entry (object or null) per query.
pub fn parse(body: &[u8], expected: usize) -> Result<Vec<Option<ArmEntry>>, SourceError> {
    let v: Value = serde_json::from_slice(body).map_err(|e| SourceError::Invalid(e.to_string()))?;
    let arr = v.as_array().ok_or_else(|| SourceError::Invalid("not an array".into()))?;
    if arr.len() != expected {
        return Err(SourceError::Invalid(format!("{} answers for {expected} queries", arr.len())));
    }
    Ok(arr
        .iter()
        .map(|e| {
            e.as_object().map(|o| ArmEntry {
                anilist: model::opt_id(int(o.get("anilist"))),
                myanimelist: model::opt_id(int(o.get("myanimelist"))),
                kitsu: model::opt_id(int(o.get("kitsu"))),
                tvdb: Answer::new(int(o.get("thetvdb")), int(o.get("thetvdb-season"))),
                tmdb_movie: model::opt_id(int(o.get("themoviedb")))
                    .filter(|_| o.get("media").and_then(Value::as_str) == Some("MOVIE")),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_probe_shaped_answers() {
        let body = br#"[
            {"anidb":19977,"anilist":209939,"kitsu":50629,"myanimelist":63816,"anime-planet":"frieren-s3","media":"TV","thetvdb":424536,"thetvdb-season":3},
            {"anidb":19584,"anilist":198966,"kitsu":50163,"myanimelist":62516,"thetvdb":null,"thetvdb-season":null},
            null
        ]"#;
        let got = parse(body, 3).unwrap();
        assert_eq!(got[0].unwrap().tvdb, Some(Answer { tvdb_id: 424536, season: Some(3) }));
        assert_eq!(got[0].unwrap().kitsu, Some(50629));
        assert_eq!(got[1].unwrap().tvdb, None);
        assert_eq!(got[1].unwrap().anilist, Some(198966));
        assert_eq!(got[2], None);
        assert!(parse(body, 2).is_err());
        assert!(parse(b"{}", 1).is_err());
        assert_eq!(parse(br#"[{"thetvdb":-5}]"#, 1).unwrap()[0].unwrap().tvdb, None);
    }

    #[test]
    fn tmdb_only_for_movies() {
        // Shapes from the 2026-10-29 probe: Suzume, and Frieren whose `themoviedb` is a TV id.
        let body = br#"[
            {"anilist":142770,"media":"MOVIE","themoviedb":916224,"themoviedb-season":null,"thetvdb":null,"thetvdb-season":null},
            {"anilist":154587,"media":"TV","themoviedb":209867,"themoviedb-season":1,"thetvdb":424536,"thetvdb-season":1},
            {"anilist":1,"themoviedb":5}
        ]"#;
        let got = parse(body, 3).unwrap();
        assert_eq!(got[0].unwrap().tmdb_movie, Some(916224));
        assert_eq!(got[0].unwrap().tvdb, None);
        assert_eq!(got[1].unwrap().tmdb_movie, None);
        assert_eq!(got[2].unwrap().tmdb_movie, None, "unknown media is not trusted");
    }
}
