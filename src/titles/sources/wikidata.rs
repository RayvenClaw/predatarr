//! Wikidata as a gap filler (docs/specs/language-titles.md §5.3): the German label and aliases of
//! items the other sources know nothing about, found by their public catalogue ids.
//!
//! Only validated digits and `tt` ids are ever put into a query, so nothing a response, an *arr or
//! a user supplied can change what is asked.

use std::collections::HashMap;

use serde::Deserialize;

use crate::db::titles::FoundAlias;
use crate::titles::index::MediaKind;
use crate::titles::library::clean_title;

pub const BASE: &str = "https://query.wikidata.org";
pub const PATH: &str = "/sparql";
/// Ids per request.
pub const BATCH: usize = 50;
/// Largest answer read.
pub const MAX_BODY: usize = 1024 * 1024;

/// An item to look up, with the ids it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub media_id: i64,
    pub kind: MediaKind,
    pub imdb: Option<u64>,
    pub tvdb: Option<u64>,
    pub tmdb: Option<u64>,
}

/// Which Wikidata property an id is matched against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Prop {
    Imdb,
    Tvdb,
    TmdbMovie,
    TmdbTv,
}

impl Prop {
    fn tag(self) -> &'static str {
        match self {
            Self::Imdb => "imdb",
            Self::Tvdb => "tvdb",
            Self::TmdbMovie => "tmdbm",
            Self::TmdbTv => "tmdbt",
        }
    }

    fn property(self) -> &'static str {
        match self {
            Self::Imdb => "P345",
            Self::Tvdb => "P4835",
            Self::TmdbMovie => "P4947",
            Self::TmdbTv => "P4983",
        }
    }

    fn parse(tag: &str) -> Option<Self> {
        [Self::Imdb, Self::Tvdb, Self::TmdbMovie, Self::TmdbTv].into_iter().find(|p| p.tag() == tag)
    }
}

fn value(p: Prop, id: u64) -> String {
    match p {
        Prop::Imdb => format!("tt{id:07}"),
        _ => id.to_string(),
    }
}

fn lookups(c: &Candidate) -> Vec<(Prop, u64)> {
    let mut out = Vec::new();
    if let Some(i) = c.imdb {
        out.push((Prop::Imdb, i));
    }
    match c.kind {
        MediaKind::Movie => out.extend(c.tmdb.map(|t| (Prop::TmdbMovie, t))),
        MediaKind::Series => {
            out.extend(c.tvdb.map(|t| (Prop::Tvdb, t)));
            out.extend(c.tmdb.map(|t| (Prop::TmdbTv, t)));
        }
    }
    out
}

/// The SPARQL query for `batch` (at most [`BATCH`] items).
pub fn query(batch: &[Candidate]) -> String {
    let mut by_prop: HashMap<Prop, Vec<String>> = HashMap::new();
    for c in batch {
        for (p, id) in lookups(c) {
            by_prop.entry(p).or_default().push(format!("\"{}\"", value(p, id)));
        }
    }
    let mut parts = Vec::new();
    for p in [Prop::Imdb, Prop::Tvdb, Prop::TmdbMovie, Prop::TmdbTv] {
        if let Some(values) = by_prop.get_mut(&p) {
            values.sort();
            values.dedup();
            parts.push(format!(
                "{{ VALUES ?v {{ {} }} ?i wdt:{} ?v . BIND(\"{}\" AS ?kind) }}",
                values.join(" "),
                p.property(),
                p.tag()
            ));
        }
    }
    format!(
        "SELECT ?kind ?v ?l ?a WHERE {{ {} OPTIONAL {{ ?i rdfs:label ?l FILTER(lang(?l) = \"de\") }} \
         OPTIONAL {{ ?i skos:altLabel ?a FILTER(lang(?a) = \"de\") }} }}",
        parts.join(" UNION ")
    )
}

#[derive(Deserialize)]
struct Response {
    results: Results,
}

#[derive(Deserialize)]
struct Results {
    bindings: Vec<HashMap<String, Cell>>,
}

#[derive(Deserialize)]
struct Cell {
    value: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    /// What was found, for the items of the batch.
    pub found: Vec<FoundAlias>,
    /// Items with at least one German title.
    pub hit: Vec<i64>,
}

/// The answer was too large or not the SPARQL JSON it should be.
#[derive(Debug, PartialEq, Eq)]
pub struct BadAnswer;

/// Read a SPARQL JSON answer for `batch`.
pub fn parse(body: &[u8], batch: &[Candidate]) -> Result<Parsed, BadAnswer> {
    if body.len() > MAX_BODY {
        return Err(BadAnswer);
    }
    let r: Response = serde_json::from_slice(body).map_err(|_| BadAnswer)?;
    let mut index: HashMap<(Prop, String), Vec<i64>> = HashMap::new();
    for c in batch {
        for (p, id) in lookups(c) {
            index.entry((p, value(p, id))).or_default().push(c.media_id);
        }
    }
    let mut found: Vec<FoundAlias> = Vec::new();
    let mut hit: Vec<i64> = Vec::new();
    for row in r.results.bindings {
        let (Some(kind), Some(v)) = (row.get("kind"), row.get("v")) else { continue };
        let Some(prop) = Prop::parse(&kind.value) else { continue };
        let Some(media) = index.get(&(prop, v.value.clone())) else { continue };
        for (cell, role) in [("l", "official"), ("a", "alternative")] {
            let Some(title) = row.get(cell).and_then(|c| clean_title(&c.value)) else { continue };
            for m in media {
                if !found.iter().any(|f| f.media_id == *m && f.title.eq_ignore_ascii_case(&title)) {
                    found.push(FoundAlias { media_id: *m, title: title.clone(), role, region: None, lang: "de" });
                }
                if !hit.contains(m) {
                    hit.push(*m);
                }
            }
        }
    }
    Ok(Parsed { found, hit })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: i64, kind: MediaKind, imdb: Option<u64>, tvdb: Option<u64>, tmdb: Option<u64>) -> Candidate {
        Candidate { media_id: id, kind, imdb, tvdb, tmdb }
    }

    #[test]
    fn the_query_holds_only_validated_ids() {
        let q = query(&[
            cand(1, MediaKind::Movie, Some(68646), None, Some(238)),
            cand(2, MediaKind::Series, Some(5753856), Some(334824), Some(70523)),
        ]);
        assert!(q.contains("VALUES ?v { \"tt0068646\" \"tt5753856\" } ?i wdt:P345"), "{q}");
        assert!(q.contains("\"238\" } ?i wdt:P4947"), "a movie's TMDB id is the movie property");
        assert!(q.contains("\"334824\" } ?i wdt:P4835"));
        assert!(q.contains("\"70523\" } ?i wdt:P4983"), "a series' TMDB id is the TV property");
        assert!(q.contains("lang(?l) = \"de\"") && q.contains("skos:altLabel"));
        assert!(!q.contains('\n'));
    }

    #[test]
    fn the_german_label_and_aliases_are_read_for_the_right_items() {
        let batch = [
            cand(1, MediaKind::Movie, Some(68646), None, Some(238)),
            cand(2, MediaKind::Movie, Some(133093), None, None),
        ];
        let body = br#"{"results":{"bindings":[
          {"kind":{"value":"imdb"},"v":{"value":"tt0068646"},"l":{"value":"Der Pate"},"a":{"value":"Mario Puzo's Der Pate"}},
          {"kind":{"value":"imdb"},"v":{"value":"tt0068646"},"l":{"value":"Der Pate"}},
          {"kind":{"value":"tmdbm"},"v":{"value":"238"},"l":{"value":"Der Pate"}},
          {"kind":{"value":"imdb"},"v":{"value":"tt0133093"}},
          {"kind":{"value":"imdb"},"v":{"value":"tt9999999"},"l":{"value":"Unbekannt"}},
          {"kind":{"value":"zzz"},"v":{"value":"tt0068646"},"l":{"value":"Falsch"}}
        ]}}"#;
        let p = parse(body, &batch).unwrap();
        assert_eq!(p.hit, vec![1], "item 2 has no German title, an id nobody asked about is ignored");
        let titles: Vec<(&str, &str)> = p.found.iter().map(|f| (f.title.as_str(), f.role)).collect();
        assert_eq!(titles, vec![("Der Pate", "official"), ("Mario Puzo's Der Pate", "alternative")]);
    }

    #[test]
    fn bad_answers_are_errors() {
        assert!(parse(b"not json", &[]).is_err());
        assert!(parse(b"{}", &[]).is_err());
        assert!(parse(&vec![b' '; MAX_BODY + 1], &[]).is_err());
        let ctrl = br#"{"results":{"bindings":[{"kind":{"value":"imdb"},"v":{"value":"tt0000001"},"l":{"value":"a\u0000b"}}]}}"#;
        let p = parse(ctrl, &[cand(1, MediaKind::Movie, Some(1), None, None)]).unwrap();
        assert!(p.found.is_empty(), "a title with a control character is dropped");
    }

    #[test]
    fn an_item_without_ids_asks_nothing() {
        assert_eq!(lookups(&cand(1, MediaKind::Movie, None, Some(5), None)), vec![], "a movie has no TVDB id");
    }
}
