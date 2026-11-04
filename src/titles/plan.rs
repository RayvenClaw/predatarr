//! Query expansion (docs/specs/language-titles.md §7.2): the extra text searches that go with an
//! id search. Pure: it plans, the indexer service runs the plan.

use super::index::ItemData;
use super::normalize;
use crate::indexers::params::{Mode, Query};
use crate::indexers::xml::Caps;

/// Most characters of a title sent to an indexer.
const MAX_QUERY_CHARS: usize = 120;

fn caps_mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Movie => "movie-search",
        Mode::TvSearch => "tv-search",
        _ => "search",
    }
}

fn takes_q(caps: Option<&Caps>, mode: Mode) -> bool {
    match caps {
        None => true,
        Some(c) => c.mode(caps_mode(mode)).is_some_and(|m| m.params.iter().any(|p| p == "q")),
    }
}

/// One extra search and where its title came from: `arr`, `imdb`, `wikidata`, `manual` (an alias
/// of that source) or `library` (the *arr's own title of the item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra {
    pub query: Query,
    pub source: String,
}

/// The text queries for `item`, best first, at most `max_extra`. The search the *arr sent is not
/// in the list; it always runs first and unchanged.
pub fn extra_queries(item: &ItemData, base: &Query, caps: Option<&Caps>, max_extra: usize) -> Vec<Query> {
    extra_plan(item, base, caps, max_extra).into_iter().map(|e| e.query).collect()
}

/// [`extra_queries`], each with the source of the title it searches for.
pub fn extra_plan(item: &ItemData, base: &Query, caps: Option<&Caps>, max_extra: usize) -> Vec<Extra> {
    if max_extra == 0 || !matches!(base.mode, Mode::Movie | Mode::TvSearch | Mode::Search) {
        return Vec::new();
    }
    let Some(first) = item.search_titles.first() else {
        return Vec::new();
    };
    // Which mode carries the text: the *arr's own if the indexer takes `q` there, else plain search.
    let mode = if takes_q(caps, base.mode) {
        base.mode
    } else if base.mode != Mode::Search && caps.is_none_or(|c| takes_q(Some(c), Mode::Search)) {
        Mode::Search
    } else {
        return Vec::new();
    };
    let g = clean(first);
    let two_spellings = normalize::has_two_spellings(&g);
    let source_of = |i: usize| item.search_sources.get(i).cloned().unwrap_or_else(|| "arr".to_owned());
    let first_source = source_of(0);
    let mut texts: Vec<(String, String)> = vec![(g.clone(), first_source.clone())];
    // The spelling a release most likely has comes right after the title itself.
    let spelled = normalize::plain_cased(&if two_spellings { normalize::transliterate_cased(&g) } else { g.clone() });
    texts.push((spelled, first_source.clone()));
    texts.push((clean(&item.expected), "library".to_owned()));
    if two_spellings {
        texts.push((normalize::plain_cased(&normalize::drop_dots_cased(&g)), first_source.clone()));
    }
    for (i, alt) in item.search_titles.iter().enumerate().skip(1).take(2) {
        texts.push((clean(alt), source_of(i)));
    }
    // `Amélie` and `Amelie` are one title to [`normalize`], but two searches to an indexer.
    let mut seen: Vec<(String, bool)> = Vec::new();
    let mut out = Vec::new();
    for (t, source) in texts {
        let Some(n) = normalize::normalize(&t) else { continue };
        let key = (n, t.is_ascii());
        if t.is_empty() || seen.contains(&key) {
            continue;
        }
        seen.push(key);
        if let Some(query) = text_query(base, mode, &t) {
            out.push(Extra { query, source });
        }
        if out.len() >= max_extra {
            break;
        }
    }
    out
}

fn clean(title: &str) -> String {
    normalize::release_form(title, ' ').chars().take(MAX_QUERY_CHARS).collect()
}

/// `base` as a text search for `title`: ids dropped, season and episode kept.
fn text_query(base: &Query, mode: Mode, title: &str) -> Option<Query> {
    let mut q = base.clone();
    q.mode = mode;
    q.imdbid = None;
    q.tmdbid = None;
    q.tvdbid = None;
    q.tvmazeid = None;
    q.rid = None;
    q.offset = 0;
    q.owner = Some(base.terms()).filter(|t| !t.is_empty());
    q.q = Some(title.to_owned());
    if base.mode == Mode::TvSearch && mode == Mode::Search {
        // Plain search has no season or episode parameter: put them in the text.
        let season: u32 = base.season.as_deref()?.parse().ok()?;
        q.q = Some(match base.ep.as_deref().map(str::parse::<u32>) {
            Some(Ok(ep)) => format!("{title} S{season:02}E{ep:02}"),
            Some(Err(_)) => return None,
            None => format!("{title} S{season:02}"),
        });
        q.season = None;
        q.ep = None;
    }
    Some(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexers::xml::Mode as CapsMode;
    use crate::titles::index::{AliasInput, MediaInput, MediaKind, TitleIndex};

    fn item(title: &str, german: &[&str]) -> ItemData {
        let idx = TitleIndex::build(vec![MediaInput {
            media_id: 1,
            instance_id: 1,
            kind: MediaKind::Series,
            tvdb_id: Some(1),
            tmdb_id: None,
            imdb_id: None,
            title: title.into(),
            year: None,
            aliases: german
                .iter()
                .map(|g| AliasInput {
                    title: (*g).into(),
                    source: "imdb".into(),
                    role: "official".into(),
                    rank: 0,
                    blocked: false,
                })
                .collect(),
        }])
        .finish();
        idx.item(0).clone()
    }

    fn base(q: &str) -> Query {
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(q.as_bytes()).into_owned().collect();
        Query::parse(&pairs).unwrap()
    }

    fn texts(v: &[Query]) -> Vec<String> {
        v.iter().map(|q| q.q.clone().unwrap()).collect()
    }

    #[test]
    fn a_german_title_adds_its_spellings_then_the_original_title() {
        let it = item("Beauty and the Beast", &["Die Schöne und das Biest"]);
        let b = base("t=tvsearch&tvdbid=5&imdbid=tt0903747&season=1&ep=2&cat=5030&extended=1");
        let v = extra_queries(&it, &b, None, 6);
        assert_eq!(
            texts(&v),
            vec![
                "Die Schöne und das Biest",
                "Die Schoene und das Biest",
                "Beauty and the Beast",
                "Die Schone und das Biest"
            ]
        );
        for q in &v {
            assert_eq!((q.tvdbid.as_deref(), q.imdbid.as_deref()), (None, None), "ids are dropped");
            assert_eq!((q.season.as_deref(), q.ep.as_deref()), (Some("1"), Some("2")), "season and episode stay");
            assert_eq!(q.mode, Mode::TvSearch);
            assert_eq!(q.owner.as_deref(), Some("imdb:0903747 tvdb:5"), "a hunt can purge it by id");
        }
    }

    #[test]
    fn an_accented_title_adds_its_plain_spelling_then_the_original_title() {
        let b = base("t=movie&tmdbid=1");
        let it = item("Amelie", &["Le Fabuleux Destin d'Amélie Poulain"]);
        assert_eq!(
            texts(&extra_queries(&it, &b, None, 6)),
            vec!["Le Fabuleux Destin dAmélie Poulain", "Le Fabuleux Destin dAmelie Poulain", "Amelie"]
        );
        let it = item("Pan's Labyrinth", &["El Laberinto del Niño"]);
        assert_eq!(
            texts(&extra_queries(&it, &b, None, 2)),
            vec!["El Laberinto del Niño", "El Laberinto del Nino"],
            "the budget keeps the spelling a release most likely has"
        );
        let it = item("Sørens Film", &["Soerens Film", "Søren Kierkegaard"]);
        assert_eq!(
            texts(&extra_queries(&it, &b, None, 6)),
            vec!["Soerens Film", "Sørens Film", "Søren Kierkegaard"],
            "a title without accents adds nothing"
        );
    }

    #[test]
    fn a_nordic_title_gets_both_spellings() {
        let it = item("The Hunt", &["Jagten på Søren"]);
        assert_eq!(
            texts(&extra_queries(&it, &base("t=movie&tmdbid=1"), None, 6)),
            vec!["Jagten på Søren", "Jagten paa Soeren", "The Hunt", "Jagten pa Soren"]
        );
    }

    #[test]
    fn an_umlaut_and_an_accent_lose_both_in_the_spellings() {
        let it = item("Cafe", &["Schönes Café"]);
        assert_eq!(
            texts(&extra_queries(&it, &base("t=movie&tmdbid=1"), None, 6)),
            vec!["Schönes Café", "Schoenes Cafe", "Cafe", "Schones Cafe"]
        );
    }

    #[test]
    fn the_budget_cuts_the_list() {
        let it = item("Beauty and the Beast", &["Die Schöne und das Biest"]);
        let b = base("t=tvsearch&tvdbid=5&season=1");
        assert_eq!(extra_queries(&it, &b, None, 2).len(), 2);
        assert!(extra_queries(&it, &b, None, 0).is_empty());
    }

    #[test]
    fn nothing_german_nothing_extra() {
        let it = item("Dark", &[]);
        assert!(extra_queries(&it, &base("t=tvsearch&tvdbid=5"), None, 3).is_empty());
        // A German title equal to the expected one is no alias.
        let it = item("Dark", &["Dark"]);
        assert!(extra_queries(&it, &base("t=tvsearch&tvdbid=5"), None, 3).is_empty());
    }

    #[test]
    fn duplicates_collapse() {
        let it = item("Der Pate", &["Der Pate", "der pate"]);
        assert!(extra_queries(&it, &base("t=movie&tmdbid=1"), None, 3).is_empty());
        let it = item("The Godfather", &["Der Pate", "Der Pate!"]);
        assert_eq!(texts(&extra_queries(&it, &base("t=movie&tmdbid=1"), None, 6)), vec!["Der Pate", "The Godfather"]);
    }

    #[test]
    fn caps_decide_which_mode_carries_the_text() {
        let it = item("The Godfather", &["Der Pate"]);
        let b = base("t=movie&tmdbid=1&imdbid=tt0068646");
        let no_q = Caps {
            modes: vec![CapsMode { name: "movie-search".into(), params: vec!["imdbid".into()] }],
            ..Caps::default()
        };
        assert!(extra_queries(&it, &b, Some(&no_q), 3).is_empty(), "no usable text search at all");
        let search = Caps {
            modes: vec![
                CapsMode { name: "movie-search".into(), params: vec!["imdbid".into()] },
                CapsMode { name: "search".into(), params: vec!["q".into()] },
            ],
            ..Caps::default()
        };
        assert!(extra_queries(&it, &b, Some(&search), 3).iter().all(|q| q.mode == Mode::Search));
        let ok = Caps {
            modes: vec![CapsMode { name: "movie-search".into(), params: vec!["q".into(), "imdbid".into()] }],
            ..Caps::default()
        };
        assert!(extra_queries(&it, &b, Some(&ok), 3).iter().all(|q| q.mode == Mode::Movie));
    }

    #[test]
    fn plain_search_gets_season_and_episode_in_the_text() {
        let it = item("Beauty and the Beast", &["Schöne Biest"]);
        let b = base("t=tvsearch&tvdbid=5&season=1&ep=2");
        let search_only =
            Caps { modes: vec![CapsMode { name: "search".into(), params: vec!["q".into()] }], ..Caps::default() };
        let v = extra_queries(&it, &b, Some(&search_only), 1);
        assert_eq!(texts(&v), vec!["Schöne Biest S01E02"]);
        assert_eq!((v[0].season.as_deref(), v[0].ep.as_deref()), (None, None));
        // a daily show's episode cannot be written that way: skipped
        let daily = base("t=tvsearch&tvdbid=5&season=2024&ep=10/05");
        assert!(extra_queries(&it, &daily, Some(&search_only), 3).is_empty());
    }

    #[test]
    fn titles_are_cleaned_and_bounded() {
        let it = item("X", &["Wer? Wie: Was!"]);
        let v = extra_queries(&it, &base("t=search&q=x"), None, 1);
        assert_eq!(texts(&v), vec!["Wer Wie Was"]);
        let long = "wortwortwort ".repeat(12);
        let it = item("X", &[long.trim()]);
        assert!(
            extra_queries(&it, &base("t=search&q=x"), None, 1)[0].q.as_ref().unwrap().chars().count()
                <= MAX_QUERY_CHARS
        );
    }
}
