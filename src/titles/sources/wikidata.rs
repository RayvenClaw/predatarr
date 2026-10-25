//! Wikidata as a gap filler (docs/specs/language-titles.md §5.3): the labels and aliases, in the
//! languages instances ask for, of items the other sources know nothing about, found by their
//! public catalogue ids.
//!
//! Only validated digits, `tt` ids and language codes from [`lang::LANGUAGES`] are ever put into a
//! query, so nothing a response, an *arr or a user supplied can change what is asked.

use std::collections::HashMap;

use serde::Deserialize;

use crate::db::titles::FoundAlias;
use crate::titles::index::MediaKind;
use crate::titles::lang::{self, Langs};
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

/// The SPARQL query for `batch` (at most [`BATCH`] items) and the languages of `langs`.
pub fn query(batch: &[Candidate], langs: Langs) -> String {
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
    let codes: Vec<String> = langs.iter().map(|l| format!("\"{}\"", l.code)).collect();
    let codes = codes.join(", ");
    // A UNION, not two OPTIONALs: those would answer every label paired with every alias.
    format!(
        "SELECT ?kind ?v ?l ?a WHERE {{ {} OPTIONAL {{ {{ ?i rdfs:label ?l FILTER(lang(?l) IN ({codes})) }} \
         UNION {{ ?i skos:altLabel ?a FILTER(lang(?a) IN ({codes})) }} }} }}",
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
    /// A label's language tag.
    #[serde(rename = "xml:lang")]
    lang: Option<String>,
}

impl Cell {
    /// The language of a label, when it is one of `langs` (`pt-br` counts as `pt`).
    fn lang_in(&self, langs: Langs) -> Option<&'static str> {
        let tag = self.lang.as_deref()?.split('-').next()?;
        lang::find(&tag.to_ascii_lowercase()).map(|l| l.code).filter(|c| langs.allows(c))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Parsed {
    /// What was found, for the items of the batch.
    pub found: Vec<FoundAlias>,
    /// Items with at least one title in a language asked for.
    pub hit: Vec<i64>,
}

/// The answer was too large or not the SPARQL JSON it should be.
#[derive(Debug, PartialEq, Eq)]
pub struct BadAnswer;

/// Read a SPARQL JSON answer for `batch`, keeping labels in the languages of `langs`.
pub fn parse(body: &[u8], batch: &[Candidate], langs: Langs) -> Result<Parsed, BadAnswer> {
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
            let Some(cell) = row.get(cell) else { continue };
            let (Some(title), Some(lang)) = (clean_title(&cell.value), cell.lang_in(langs)) else { continue };
            for m in media {
                if !found.iter().any(|f| f.media_id == *m && f.title.eq_ignore_ascii_case(&title)) {
                    found.push(FoundAlias { media_id: *m, title: title.clone(), role, region: None, lang });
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
        let q = query(
            &[
                cand(1, MediaKind::Movie, Some(68646), None, Some(238)),
                cand(2, MediaKind::Series, Some(5753856), Some(334824), Some(70523)),
            ],
            Langs::of(&["fr", "de"]),
        );
        assert!(q.contains("VALUES ?v { \"tt0068646\" \"tt5753856\" } ?i wdt:P345"), "{q}");
        assert!(q.contains("\"238\" } ?i wdt:P4947"), "a movie's TMDB id is the movie property");
        assert!(q.contains("\"334824\" } ?i wdt:P4835"));
        assert!(q.contains("\"70523\" } ?i wdt:P4983"), "a series' TMDB id is the TV property");
        assert!(q.contains("lang(?l) IN (\"de\", \"fr\")") && q.contains("skos:altLabel"), "{q}");
        assert!(!q.contains('\n'));
    }

    #[test]
    fn labels_and_aliases_are_read_for_the_right_items_and_languages() {
        let batch = [
            cand(1, MediaKind::Movie, Some(68646), None, Some(238)),
            cand(2, MediaKind::Movie, Some(133093), None, None),
        ];
        let body = br#"{"results":{"bindings":[
          {"kind":{"value":"imdb"},"v":{"value":"tt0068646"},"l":{"value":"Der Pate","xml:lang":"de"}},
          {"kind":{"value":"imdb"},"v":{"value":"tt0068646"},"a":{"value":"Mario Puzo's Der Pate","xml:lang":"de"}},
          {"kind":{"value":"imdb"},"v":{"value":"tt0068646"},"l":{"value":"Le Parrain","xml:lang":"fr"}},
          {"kind":{"value":"tmdbm"},"v":{"value":"238"},"l":{"value":"Der Pate","xml:lang":"de"}},
          {"kind":{"value":"tmdbm"},"v":{"value":"238"},"a":{"value":"Il Padrino","xml:lang":"it"}},
          {"kind":{"value":"tmdbm"},"v":{"value":"238"},"a":{"value":"Ohne Sprache"}},
          {"kind":{"value":"imdb"},"v":{"value":"tt0133093"}},
          {"kind":{"value":"imdb"},"v":{"value":"tt0133093"},"l":{"value":"Matrix","xml:lang":"it"}},
          {"kind":{"value":"imdb"},"v":{"value":"tt9999999"},"l":{"value":"Unbekannt","xml:lang":"de"}},
          {"kind":{"value":"zzz"},"v":{"value":"tt0068646"},"l":{"value":"Falsch","xml:lang":"de"}}
        ]}}"#;
        let p = parse(body, &batch, Langs::of(&["de", "fr"])).unwrap();
        assert_eq!(p.hit, vec![1], "item 2 has no title asked for, an id nobody asked about is ignored");
        let titles: Vec<(&str, &str, &str)> = p.found.iter().map(|f| (f.title.as_str(), f.role, f.lang)).collect();
        assert_eq!(
            titles,
            vec![
                ("Der Pate", "official", "de"),
                ("Mario Puzo's Der Pate", "alternative", "de"),
                ("Le Parrain", "official", "fr"),
            ]
        );
    }

    #[test]
    fn bad_answers_are_errors() {
        let de = Langs::of(&["de"]);
        assert!(parse(b"not json", &[], de).is_err());
        assert!(parse(b"{}", &[], de).is_err());
        assert!(parse(&vec![b' '; MAX_BODY + 1], &[], de).is_err());
        let ctrl = br#"{"results":{"bindings":[{"kind":{"value":"imdb"},"v":{"value":"tt0000001"},"l":{"value":"a\u0000b","xml:lang":"de"}}]}}"#;
        let p = parse(ctrl, &[cand(1, MediaKind::Movie, Some(1), None, None)], de).unwrap();
        assert!(p.found.is_empty(), "a title with a control character is dropped");
    }

    #[test]
    fn an_item_without_ids_asks_nothing() {
        assert_eq!(lookups(&cand(1, MediaKind::Movie, None, Some(5), None)), vec![], "a movie has no TVDB id");
    }
}
