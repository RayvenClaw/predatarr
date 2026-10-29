//! Offline AniList/MAL → TVDB lists (Kometa Anime-IDs, Fribb anime-lists),
//! used when ARM is down or has no answer (spec §3.2, §7.2).
//!
//! Lists are data, parsed with serde only. A download smaller than 80 % of
//! the previous one is rejected (truncation or poisoning guard); files are
//! replaced atomically. They are downloaded at runtime, never shipped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use super::mapping::Answer;
use super::model;
use super::net::int;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListName {
    Kometa,
    Fribb,
}

impl ListName {
    pub const ALL: [Self; 2] = [Self::Kometa, Self::Fribb];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kometa => "kometa",
            Self::Fribb => "fribb",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Self::Kometa => "kometa.json",
            Self::Fribb => "fribb.json",
        }
    }
}

/// One parsed list.
#[derive(Debug, Default)]
pub struct IdList {
    pub by_anilist: HashMap<i64, Answer>,
    /// AniList id → TMDB movie id (Fribb only: Kometa's list has no TMDB field).
    pub movie_by_anilist: HashMap<i64, i64>,
    /// MAL id → AniList id (Jikan fallback).
    pub mal_to_anilist: HashMap<i64, i64>,
    /// Entries in the file, mapped or not (the truncation guard compares these).
    pub entries: usize,
}

impl IdList {
    fn add(&mut self, anilist: Option<i64>, mal: Option<i64>, tvdb: Option<i64>, season: Option<i64>) {
        self.entries += 1;
        let anilist = model::opt_id(anilist);
        if let (Some(a), Some(m)) = (anilist, model::opt_id(mal)) {
            self.mal_to_anilist.entry(m).or_insert(a);
        }
        if let (Some(a), Some(answer)) = (anilist, Answer::new(tvdb, season)) {
            self.by_anilist.entry(a).or_insert(answer);
        }
    }
}

#[derive(Deserialize)]
struct KometaEntry {
    #[serde(default)]
    tvdb_id: Option<Value>,
    #[serde(default)]
    tvdb_season: Option<Value>,
    #[serde(default)]
    mal_id: Option<Value>,
    #[serde(default)]
    anilist_id: Option<Value>,
}

#[derive(Deserialize)]
struct FribbEntry {
    #[serde(default, rename = "type")]
    kind: Option<Value>,
    #[serde(default)]
    themoviedb_id: Option<Value>,
    #[serde(default)]
    anilist_id: Option<Value>,
    #[serde(default)]
    mal_id: Option<Value>,
    #[serde(default)]
    tvdb_id: Option<Value>,
    #[serde(default)]
    season: Option<Value>,
}

/// A Fribb `MOVIE` entry's TMDB movie: `"themoviedb_id": {"movie": [916224]}`.
/// An entry naming several films (a trilogy under one AniDB id) is ambiguous.
fn fribb_movie(e: &FribbEntry) -> Option<i64> {
    if e.kind.as_ref().and_then(Value::as_str) != Some("MOVIE") {
        return None;
    }
    match e.themoviedb_id.as_ref()?.get("movie")? {
        Value::Array(ids) if ids.len() == 1 => model::opt_id(int(ids.first())),
        v @ Value::Number(_) => model::opt_id(int(Some(v))),
        _ => None,
    }
}

/// Parse a downloaded list. The whole file must parse.
pub fn parse(name: ListName, bytes: &[u8]) -> Result<IdList, String> {
    let mut list = IdList::default();
    match name {
        // `{ "<anidb id>": { "tvdb_id": …, "tvdb_season": …, … }, … }`
        ListName::Kometa => {
            let map: HashMap<String, KometaEntry> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            for e in map.values() {
                let season = int(e.tvdb_season.as_ref());
                list.add(int(e.anilist_id.as_ref()), int(e.mal_id.as_ref()), int(e.tvdb_id.as_ref()), season);
            }
        }
        // `[ { "anilist_id": …, "tvdb_id": …, "season": { "tvdb": … }, … }, … ]`
        ListName::Fribb => {
            let arr: Vec<FribbEntry> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            for e in &arr {
                let season = e.season.as_ref().and_then(|s| int(s.get("tvdb")));
                list.add(int(e.anilist_id.as_ref()), int(e.mal_id.as_ref()), int(e.tvdb_id.as_ref()), season);
                if let (Some(a), Some(tmdb)) = (model::opt_id(int(e.anilist_id.as_ref())), fribb_movie(e)) {
                    list.movie_by_anilist.entry(a).or_insert(tmdb);
                }
            }
        }
    }
    if list.entries == 0 {
        return Err("the list is empty".into());
    }
    Ok(list)
}

/// A new download may replace the old one only if it isn't much smaller.
pub fn accept_replacement(previous: usize, next: usize) -> bool {
    previous == 0 || next * 5 >= previous * 4
}

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("idlists")
}

pub fn path(data_dir: &Path, name: ListName) -> PathBuf {
    dir(data_dir).join(name.file())
}

/// Write via a temp file + rename, so a crash never leaves half a list.
pub fn store(data_dir: &Path, name: ListName, bytes: &[u8]) -> std::io::Result<()> {
    let dir = dir(data_dir);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".{}.tmp", name.file()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path(data_dir, name))
}

/// Load a stored list, if any (startup).
pub fn load(data_dir: &Path, name: ListName) -> Option<IdList> {
    let p = path(data_dir, name);
    let meta = std::fs::metadata(&p).ok()?;
    if meta.len() > super::net::LIST_CAP as u64 {
        return None;
    }
    let bytes = std::fs::read(&p).ok()?;
    match parse(name, &bytes) {
        Ok(l) => Some(l),
        Err(e) => {
            tracing::warn!(list = name.as_str(), error = %e, "stored id list is unreadable; ignoring it");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_both_formats() {
        let kometa = br#"{
            "17617": {"tvdb_id": 424536, "tvdb_season": 1, "tvdb_epoffset": 0, "mal_id": 52991, "anilist_id": 154587},
            "19584": {"tvdb_epoffset": 0, "mal_id": 62516, "anilist_id": 198966},
            "1": {"tvdb_id": "72025", "tvdb_season": -1, "anilist_id": 290}
        }"#;
        let k = parse(ListName::Kometa, kometa).unwrap();
        assert_eq!(k.entries, 3);
        assert_eq!(k.by_anilist[&154587], Answer { tvdb_id: 424536, season: Some(1) });
        assert!(!k.by_anilist.contains_key(&198966));
        assert_eq!(k.by_anilist[&290], Answer { tvdb_id: 72025, season: None });
        assert_eq!(k.mal_to_anilist[&62516], 198966);

        let fribb = br#"[
            {"type":"TV","anidb_id":19977,"anilist_id":209939,"mal_id":63816,"tvdb_id":424536,"season":{"tvdb":3,"tmdb":1}},
            {"type":"TV","anidb_id":19584,"anilist_id":198966,"mal_id":62516},
            {"anidb_id":1,"imdb_id":["tt1"],"themoviedb_id":{"tv":5}}
        ]"#;
        let f = parse(ListName::Fribb, fribb).unwrap();
        assert_eq!(f.entries, 3);
        assert_eq!(f.by_anilist[&209939], Answer { tvdb_id: 424536, season: Some(3) });
        assert!(f.movie_by_anilist.is_empty(), "TV entries name TMDB TV ids, never movies");

        // Movie entries as Fribb has them on 2026-10-29.
        let movies = br#"[
            {"type":"MOVIE","anidb_id":17041,"anilist_id":142770,"mal_id":50594,"themoviedb_id":{"movie":[916224]}},
            {"type":"MOVIE","anidb_id":2,"anilist_id":7,"themoviedb_id":{"movie":[73529,73530]}},
            {"type":"MOVIE","anidb_id":3,"anilist_id":8,"themoviedb_id":{"movie":5}},
            {"type":"TV","anidb_id":4,"anilist_id":9,"themoviedb_id":{"movie":[6]}}
        ]"#;
        let m = parse(ListName::Fribb, movies).unwrap();
        assert_eq!(m.movie_by_anilist.get(&142770), Some(&916224));
        assert_eq!(m.movie_by_anilist.get(&7), None, "several films: ambiguous");
        assert_eq!(m.movie_by_anilist.get(&8), Some(&5));
        assert_eq!(m.movie_by_anilist.get(&9), None);

        assert!(parse(ListName::Fribb, b"[]").is_err());
        assert!(parse(ListName::Fribb, b"{}").is_err());
        assert!(parse(ListName::Kometa, b"[1]").is_err());
    }

    #[test]
    fn truncation_guard() {
        assert!(accept_replacement(0, 1));
        assert!(accept_replacement(1000, 800));
        assert!(!accept_replacement(1000, 799));
        assert!(accept_replacement(1000, 5000));
    }

    #[test]
    fn store_and_load_round_trip() {
        let dir = crate::testutil::tempdir().unwrap();
        store(dir.path(), ListName::Fribb, br#"[{"anilist_id":1,"tvdb_id":2}]"#).unwrap();
        assert_eq!(load(dir.path(), ListName::Fribb).unwrap().by_anilist[&1].tvdb_id, 2);
        assert!(load(dir.path(), ListName::Kometa).is_none());
    }
}
