//! Query expansion (docs/specs/language-titles.md §7.2): the extra text searches that go with an
//! id search. Pure: it plans, the indexer service runs the plan.

use super::index::ItemData;
use super::normalize;
use crate::indexers::combine::takes_numbers;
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
    extra_plan(item, base, caps, max_extra, None).into_iter().map(|e| e.query).collect()
}

/// The episode number of an anime search: Sonarr sends the absolute number as the text of an id
/// search with no season (`t=tvsearch&tvdbid=…&q=04`). Digits only, at most four.
pub fn anime_number(base: &Query) -> Option<&str> {
    let q = base.q.as_deref()?;
    let has_id = base.tvdbid.is_some() || base.tvmazeid.is_some() || base.imdbid.is_some() || base.tmdbid.is_some();
    (base.mode == Mode::TvSearch
        && has_id
        && base.season.is_none()
        && base.ep.is_none()
        && (1..=4).contains(&q.len())
        && q.bytes().all(|b| b.is_ascii_digit()))
    .then_some(q)
}

/// [`extra_queries`], each with the source of the title it searches for. `episode` is the season
/// and episode an anime search's absolute number stands for, when the library knows it.
pub fn extra_plan(
    item: &ItemData,
    base: &Query,
    caps: Option<&Caps>,
    max_extra: usize,
    episode: Option<(u32, u32)>,
) -> Vec<Extra> {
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
    // Whether that function has parameters for a season and episode, or they go into the text.
    let ep = base.ep.clone().or_else(|| episode.map(|(_, e)| e.to_string()));
    let numbers = caps.map_or(mode == Mode::TvSearch, |c| takes_numbers(c, &Query { mode, ep, ..base.clone() }));
    let via = Carrier { mode, numbers };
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
        for query in forms(base, via, &t, episode) {
            out.push(Extra { query, source: source.clone() });
            if out.len() >= max_extra {
                return out;
            }
        }
    }
    out
}

/// The search function that carries a title as text.
#[derive(Clone, Copy)]
struct Carrier {
    mode: Mode,
    /// It has parameters for a season and episode; else they go into the text.
    numbers: bool,
}

/// The searches for one title. An anime search keeps its episode number, in the form German
/// releases mostly use (`S01E04`, when the library knows which episode the number is) and in the
/// absolute one (`<title> 04`): without it the title alone asks for the newest releases of the
/// whole series, and older episodes are never found.
fn forms(base: &Query, via: Carrier, title: &str, episode: Option<(u32, u32)>) -> Vec<Query> {
    let Some(number) = anime_number(base) else {
        return text_query(base, via, title).into_iter().collect();
    };
    let mut out = Vec::new();
    if let Some((season, ep)) = episode {
        let mut standard = base.clone();
        standard.q = None;
        standard.season = Some(season.to_string());
        standard.ep = Some(ep.to_string());
        out.extend(text_query(&standard, via, title));
    }
    let mut absolute = base.clone();
    absolute.q = None;
    out.extend(text_query_in(&absolute, via, &format!("{title} {number}"), true));
    out
}

fn clean(title: &str) -> String {
    normalize::release_form(title, ' ').chars().take(MAX_QUERY_CHARS).collect()
}

/// `base` as a text search for `title`: ids dropped, season and episode kept.
fn text_query(base: &Query, via: Carrier, title: &str) -> Option<Query> {
    text_query_in(base, via, title, false)
}

/// [`text_query`]; `bare`: a plain search without a season is fine (the title carries the number).
fn text_query_in(base: &Query, via: Carrier, title: &str, bare: bool) -> Option<Query> {
    let mut q = base.clone();
    q.mode = via.mode;
    q.imdbid = None;
    q.tmdbid = None;
    q.tvdbid = None;
    q.tvmazeid = None;
    q.rid = None;
    q.offset = 0;
    q.owner = Some(base.terms()).filter(|t| !t.is_empty());
    // The title replaces what the *arr searched for; an anime search's number goes with it
    // ([`forms`]), and the owner keeps the *arr's own terms.
    q.q = Some(title.to_owned());
    if base.mode == Mode::TvSearch && !via.numbers {
        // Plain search has no season or episode parameter: put them in the text.
        if bare && base.season.is_none() && base.ep.is_none() {
            return Some(q);
        }
        q.q = Some(format!("{title} {}", base.episode_text()?));
        (q.season, q.ep) = (None, None);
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
                    season_bound: false,
                })
                .collect(),
            left_out: Vec::new(),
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
        // A daily show has no such number; releases carry its date.
        let daily = base("t=tvsearch&tvdbid=5&season=2024&ep=10/05");
        assert_eq!(texts(&extra_queries(&it, &daily, Some(&search_only), 1)), vec!["Schöne Biest 2024 10 05"]);
        // Numbers that name no episode: skipped, the title alone would ask for anything of the show.
        let odd = base("t=tvsearch&tvdbid=5&season=1&ep=2-3");
        assert!(extra_queries(&it, &odd, Some(&search_only), 3).is_empty());
        // A TV search that takes nothing but text gets them there as well.
        let tv =
            Caps { modes: vec![CapsMode { name: "tv-search".into(), params: vec!["q".into()] }], ..Caps::default() };
        let v = extra_queries(&it, &b, Some(&tv), 1);
        assert_eq!(
            (texts(&v), v[0].mode, v[0].ep.as_deref()),
            (vec!["Schöne Biest S01E02".into()], Mode::TvSearch, None)
        );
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

    #[test]
    fn an_anime_search_keeps_its_episode_number() {
        let it = item("Attack on Titan", &["Angriff auf die Titanen"]);
        let b = base("t=tvsearch&tvdbid=267440&q=04&cat=5070");
        // Without the library's episode: the absolute number goes with every title.
        let v = extra_queries(&it, &b, None, 3);
        assert_eq!(texts(&v), vec!["Angriff auf die Titanen 04", "Attack on Titan 04"]);
        for q in &v {
            assert_eq!((q.season.as_deref(), q.ep.as_deref(), q.tvdbid.as_deref()), (None, None, None));
        }
        // With it, the SxxEyy form German releases use comes first, within the same budget.
        let v = extra_plan(&it, &b, None, 3, Some((1, 4)));
        let got: Vec<(String, Option<String>, Option<String>)> =
            v.iter().map(|e| (e.query.q.clone().unwrap(), e.query.season.clone(), e.query.ep.clone())).collect();
        assert_eq!(
            got,
            vec![
                ("Angriff auf die Titanen".to_owned(), Some("1".to_owned()), Some("4".to_owned())),
                ("Angriff auf die Titanen 04".to_owned(), None, None),
                ("Attack on Titan".to_owned(), Some("1".to_owned()), Some("4".to_owned())),
            ]
        );
    }

    #[test]
    fn an_anime_search_on_plain_search_puts_the_number_in_the_text() {
        let it = item("Attack on Titan", &["Angriff auf die Titanen"]);
        let b = base("t=tvsearch&tvdbid=267440&q=04&cat=5070");
        let caps = Caps {
            modes: vec![
                CapsMode { name: "search".into(), params: vec!["q".into()] },
                CapsMode { name: "tv-search".into(), params: vec!["tvdbid".into(), "season".into(), "ep".into()] },
            ],
            ..Caps::default()
        };
        let v = extra_plan(&it, &b, Some(&caps), 2, Some((1, 4)));
        assert_eq!(
            v.iter().map(|e| e.query.q.clone().unwrap()).collect::<Vec<_>>(),
            vec!["Angriff auf die Titanen S01E04", "Angriff auf die Titanen 04"]
        );
        assert!(v.iter().all(|e| e.query.mode == Mode::Search));
    }

    #[test]
    fn only_a_number_in_an_id_search_is_an_anime_episode() {
        for q in ["t=tvsearch&tvdbid=1&q=04", "t=tvsearch&tvdbid=1&q=1234"] {
            assert!(anime_number(&base(q)).is_some(), "{q}");
        }
        for q in [
            "t=tvsearch&q=04",
            "t=tvsearch&tvdbid=1&q=12345",
            "t=tvsearch&tvdbid=1&q=Show",
            "t=tvsearch&tvdbid=1&season=1&q=04",
            "t=search&q=04",
        ] {
            assert!(anime_number(&base(q)).is_none(), "{q}");
        }
    }
}
