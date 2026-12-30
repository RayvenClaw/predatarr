//! The combined entry (docs/specs/indexer-proxy.md §5.6): the *arr has one indexer per protocol
//! and predatarr asks every linked indexer behind it. What is pure lives here: fitting the *arr's
//! request to each indexer's caps, uniting their caps, and merging their answers.

use std::collections::{BTreeMap, HashSet};

use super::params::{Mode, Query};
use super::xml::{Caps, Category, Mode as CapsMode, Page, Release, Sub};

/// Results per page the combined entry announces (the *arr pages by it).
pub const LIMIT: u32 = 100;

fn takes(caps: &Caps, mode: Mode, param: &str) -> bool {
    caps.mode(mode.caps_name()).is_some_and(|m| m.params.iter().any(|p| p == param))
}

/// The *arr's request as one indexer can take it, or `None` when it cannot answer it at all.
///
/// The combined caps offer every search the linked indexers offer together, so a request may ask
/// one indexer for an id or a function it lacks: ids it does not take are dropped, and a search
/// left with nothing to search by becomes a text search for `title` (the library's title of the
/// item, with the year for a movie), the way the *arr itself searches an indexer without id
/// search. A season and episode the function has no parameter for go into the text: dropped, the
/// indexer would answer with the newest episodes of the show, whichever was asked for. Unknown caps
/// (never reached) take the request as it is.
pub fn fit(query: &Query, caps: Option<&Caps>, title: Option<&str>) -> Option<Query> {
    let Some(caps) = caps else { return Some(query.clone()) };
    let mut q = query.clone();
    if matches!(q.mode, Mode::Caps) {
        return Some(q);
    }
    name_work_in_text(caps, &mut q);
    if !caps.supports(q.mode.caps_name()) {
        if q.mode == Mode::Search || !caps.supports("search") {
            return None;
        }
        q.mode = Mode::Search;
    }
    let had_ids = [&q.imdbid, &q.tmdbid, &q.tvdbid, &q.tvmazeid, &q.rid].iter().any(|v| v.is_some());
    for (param, v) in [
        ("imdbid", &mut q.imdbid),
        ("tmdbid", &mut q.tmdbid),
        ("tvdbid", &mut q.tvdbid),
        ("tvmazeid", &mut q.tvmazeid),
        ("rid", &mut q.rid),
    ] {
        if v.is_some() && !takes(caps, q.mode, param) {
            *v = None;
        }
    }
    let has_ids = [&q.imdbid, &q.tmdbid, &q.tvdbid, &q.tvmazeid, &q.rid].iter().any(|v| v.is_some());
    if had_ids && !has_ids {
        // Nothing left to say which item: search by its title, or not at all (an unrestricted
        // search would bring the newest releases of anything). Text that came with the ids (an
        // anime episode's absolute number) says nothing about the item on its own: it follows the
        // title.
        let title = title.filter(|t| !t.is_empty())?;
        if !takes(caps, q.mode, "q") {
            return None;
        }
        q.q = Some(match &query.q {
            Some(text) => format!("{title} {text}"),
            None => title.to_owned(),
        });
        // A hunt purges the cache by the item's ids (§7.5): they ride along, outside the key.
        q.owner = Some(query.terms()).filter(|t| !t.is_empty());
    }
    if q.q.is_some() && !takes(caps, q.mode, "q") && !has_ids {
        return None;
    }
    if query.mode == Mode::TvSearch && !takes_numbers(caps, &q) && (q.mode == Mode::Search || !has_ids) {
        if let (Some(text), Some(episode)) = (&mut q.q, query.episode_text()) {
            text.push(' ');
            text.push_str(&episode);
        }
        (q.season, q.ep) = (None, None);
    }
    Some(q)
}

/// An album or book the indexer cannot be asked for by its fields goes into the text, as Lidarr and
/// Readarr themselves search an indexer without music or book search.
fn name_work_in_text(caps: &Caps, q: &mut Query) {
    let work = q.work();
    if work.is_empty() || work.iter().all(|(param, _)| takes(caps, q.mode, param)) {
        return;
    }
    let words = q.q.as_deref().into_iter().chain(work.iter().map(|(_, v)| *v)).chain(q.year.as_deref());
    let text = words.collect::<Vec<_>>().join(" ");
    if !takes(caps, q.mode, "q") {
        q.mode = Mode::Search;
    }
    q.q = Some(text);
    (q.artist, q.album, q.author, q.title, q.year) = (None, None, None, None, None);
}

/// Whether the function `q` asks has parameters for the season and episode it names.
pub(crate) fn takes_numbers(caps: &Caps, q: &Query) -> bool {
    q.mode == Mode::TvSearch && takes(caps, q.mode, "season") && (q.ep.is_none() || takes(caps, q.mode, "ep"))
}

/// Search parameters that name an item by id.
const ID_PARAMS: [&str; 7] = ["imdbid", "tmdbid", "tvdbid", "tvmazeid", "rid", "tvrageid", "traktid"];

/// An indexer's caps as predatarr uses them: for an indexer marked as ignoring ids (it announces id
/// search but answers it with the newest releases of anything), every id parameter is left out, so
/// [`fit`] searches it by the item's title and the *arr sees no id search to use.
pub fn effective(caps: Caps, ignores_ids: bool) -> Caps {
    if !ignores_ids {
        return caps;
    }
    let mut caps = caps;
    for m in &mut caps.modes {
        m.params.retain(|p| !ID_PARAMS.contains(&p.as_str()));
    }
    caps
}

/// What the combined entry announces: every search function and parameter any linked indexer
/// offers, their categories united, one page size. `None` caps (never reached) add plain text
/// search, which is what the *arr assumes of an indexer without caps.
pub fn unite(all: &[Option<Caps>]) -> Caps {
    let mut modes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut cats: BTreeMap<u32, (String, BTreeMap<u32, String>)> = BTreeMap::new();
    let mut add_mode = |name: &str, params: &[String]| {
        let e = modes.entry(name.to_owned()).or_default();
        for p in params {
            if !e.contains(p) {
                e.push(p.clone());
            }
        }
    };
    for caps in all {
        match caps {
            Some(c) => {
                for m in &c.modes {
                    add_mode(&m.name, &m.params);
                }
                for c in &c.categories {
                    let e = cats.entry(c.id).or_insert_with(|| (c.name.clone(), BTreeMap::new()));
                    for s in &c.subs {
                        e.1.entry(s.id).or_insert_with(|| s.name.clone());
                    }
                }
            }
            None => {
                let q = ["q".to_owned()];
                add_mode("search", &q);
                add_mode("tv-search", &["q".to_owned(), "season".to_owned(), "ep".to_owned()]);
                add_mode("movie-search", &q);
            }
        }
    }
    // A stable order the *arr reads the same way every time.
    let order = ["search", "tv-search", "movie-search", "audio-search", "book-search"];
    let mut modes: Vec<CapsMode> = modes.into_iter().map(|(name, params)| CapsMode { name, params }).collect();
    modes.sort_by_key(|m| order.iter().position(|o| *o == m.name).unwrap_or(order.len()));
    Caps {
        max: LIMIT,
        default: LIMIT,
        api_max: None,
        grab_max: None,
        modes,
        categories: cats
            .into_iter()
            .map(|(id, (name, subs))| Category {
                id,
                name,
                subs: subs.into_iter().map(|(id, name)| Sub { id, name }).collect(),
            })
            .collect(),
    }
}

pub fn published(r: &Release) -> i64 {
    r.pub_date.as_deref().and_then(crate::date::parse_rfc2822).unwrap_or(0)
}

/// One page from the indexers' answers (`(indexer id, page)`, in indexer order): newest first,
/// as a feed is. A guid another indexer already used gets `#<indexer id>` appended, since the
/// *arr tells releases of one entry apart by guid.
pub fn merge(pages: Vec<(i64, Page)>) -> Page {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Page::default();
    for (ix, page) in pages {
        out.total += page.total.max(page.releases.len() as u64);
        for mut r in page.releases {
            if !seen.insert(r.guid.clone()) {
                r.guid = format!("{}#{ix}", r.guid);
                seen.insert(r.guid.clone());
            }
            out.releases.push(r);
        }
    }
    // Stable: equal dates keep the indexers' order.
    out.releases.sort_by_key(|r| std::cmp::Reverse(published(r)));
    out.total = out.total.max(out.releases.len() as u64);
    out
}

/// Drop torrent releases with fewer seeders than the link asks for. The combined entry carries the
/// lowest minimum of its links, so the stricter ones are enforced here. A release that does not
/// say is kept, as the *arr would. Returns the guids of the releases dropped.
pub fn enforce_seeders(page: &mut Page, min_seeders: i64) -> Vec<String> {
    let mut dropped = Vec::new();
    if min_seeders <= 0 {
        return dropped;
    }
    page.releases.retain(|r| {
        let keep = r
            .attrs
            .iter()
            .find(|(k, _)| k == "seeders")
            .and_then(|(_, v)| v.parse::<i64>().ok())
            .is_none_or(|s| s >= min_seeders);
        if !keep {
            dropped.push(r.guid.clone());
        }
        keep
    });
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(modes: &[(&str, &[&str])]) -> Caps {
        Caps {
            max: 100,
            default: 100,
            api_max: None,
            grab_max: None,
            modes: modes
                .iter()
                .map(|(n, p)| CapsMode { name: (*n).into(), params: p.iter().map(|s| (*s).into()).collect() })
                .collect(),
            categories: vec![],
        }
    }

    fn query(s: &str) -> Query {
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(s.as_bytes()).into_owned().collect();
        Query::parse(&pairs).unwrap()
    }

    #[test]
    fn an_album_or_book_is_searched_by_text_where_its_fields_are_not_taken() {
        let album = query("t=music&artist=Ada Quill&album=Ada Quill&year=2019&cat=3000");
        let full = caps(&[("audio-search", &["q", "artist", "album"])]);
        assert_eq!(fit(&album, Some(&full), None), Some(album.clone()));
        for c in [caps(&[("search", &["q"])]), caps(&[("search", &["q"]), ("audio-search", &["genre"])])] {
            let q = fit(&album, Some(&c), None).unwrap();
            assert_eq!(q.canonical(), "t=search&q=ada quill ada quill 2019&cat=3000");
        }
        let q = fit(&album, Some(&caps(&[("audio-search", &["q", "artist"])])), None).unwrap();
        assert_eq!((q.mode, q.q.as_deref()), (Mode::Music, Some("Ada Quill Ada Quill 2019")));
        let book = query("t=book&author=Ida Quill&title=The Long Way");
        let q = fit(&book, Some(&caps(&[("search", &["q"])])), None).unwrap();
        assert_eq!(q.q.as_deref(), Some("Ida Quill The Long Way"));
        assert!(fit(&book, Some(&caps(&[("tv-search", &["q"])])), None).is_none());
    }

    #[test]
    fn ids_an_indexer_lacks_are_dropped_and_the_rest_kept() {
        let c = caps(&[("movie-search", &["q", "imdbid"])]);
        let q = fit(&query("t=movie&tmdbid=603&imdbid=0133093"), Some(&c), Some("The Matrix 1999")).unwrap();
        assert_eq!((q.imdbid.as_deref(), q.tmdbid.as_deref(), q.q.as_deref()), (Some("0133093"), None, None));
    }

    #[test]
    fn an_indexer_without_id_search_gets_the_title_as_text() {
        let c = caps(&[("search", &["q"]), ("movie-search", &["q"])]);
        let q = fit(&query("t=movie&tmdbid=603&imdbid=0133093"), Some(&c), Some("The Matrix 1999")).unwrap();
        assert_eq!((q.mode, q.q.as_deref(), q.tmdbid.as_deref()), (Mode::Movie, Some("The Matrix 1999"), None));
        assert_eq!(q.owner.as_deref(), Some("imdb:0133093 tmdb:603"), "a hunt can still purge it");
        assert!(fit(&query("t=movie&tmdbid=603"), Some(&c), None).is_none(), "no title: not asked at all");
    }

    #[test]
    fn a_missing_function_falls_back_to_plain_search_with_the_episode_in_the_text() {
        let c = caps(&[("search", &["q"])]);
        let q = fit(&query("t=tvsearch&tvdbid=81189&season=1&ep=2"), Some(&c), Some("Breaking Bad")).unwrap();
        assert_eq!((q.mode, q.q.as_deref(), q.season.as_deref()), (Mode::Search, Some("Breaking Bad S01E02"), None));
        assert!(fit(&query("t=movie&q=x"), Some(&caps(&[("tv-search", &["q"])])), None).is_none());
    }

    /// The *arr sends title searches beside its id searches, and all of them where no linked indexer
    /// takes ids; the manual search does with an episode typed in.
    #[test]
    fn a_text_search_keeps_its_episode_where_the_function_has_no_place_for_it() {
        let plain = caps(&[("search", &["q"])]);
        let bare_tv = caps(&[("search", &["q"]), ("tv-search", &["q"])]);
        let no_episodes = caps(&[("tv-search", &["q", "season"])]);
        let all = caps(&[("tv-search", &["q", "season", "ep"])]);
        let asked = |c: &Caps, query_text: &str| {
            let q = fit(&query(query_text), Some(c), None).unwrap();
            (q.mode, q.q.unwrap_or_default(), q.season, q.ep)
        };
        let text = |mode, t: &str| (mode, t.to_owned(), None, None);
        let episode = "t=tvsearch&q=mudlarks&season=2&ep=7";
        assert_eq!(asked(&plain, episode), text(Mode::Search, "mudlarks S02E07"));
        assert_eq!(asked(&bare_tv, episode), text(Mode::TvSearch, "mudlarks S02E07"));
        assert_eq!(asked(&no_episodes, episode), text(Mode::TvSearch, "mudlarks S02E07"));
        assert_eq!(asked(&plain, "t=tvsearch&q=mudlarks&season=2"), text(Mode::Search, "mudlarks S02"));
        // A season alone fits a function that knows seasons.
        let season = asked(&no_episodes, "t=tvsearch&q=mudlarks&season=2");
        assert_eq!(season, (Mode::TvSearch, "mudlarks".into(), Some("2".into()), None));
        assert_eq!(asked(&all, episode), (Mode::TvSearch, "mudlarks".into(), Some("2".into()), Some("7".into())));
        // An absolute number is in the text already; a feed asks for no episode.
        assert_eq!(asked(&plain, "t=tvsearch&q=mudlarks+08"), text(Mode::Search, "mudlarks 08"));
        assert_eq!(asked(&plain, "t=tvsearch&cat=5000"), text(Mode::Search, ""));
        // With an id there is no text to hold it: the numbers go as they came, listed or not.
        let by_id = caps(&[("tv-search", &["tvdbid"])]);
        let q = fit(&query("t=tvsearch&tvdbid=5&season=2&ep=7"), Some(&by_id), None).unwrap();
        assert_eq!((q.season.as_deref(), q.ep.as_deref(), q.q), (Some("2"), Some("7"), None));
    }

    #[test]
    fn a_daily_show_is_searched_by_its_date() {
        let plain = caps(&[("search", &["q"])]);
        let daily = query("t=tvsearch&tvdbid=71256&season=2026&ep=10/05");
        let q = fit(&daily, Some(&plain), Some("The Nightly Report")).unwrap();
        assert_eq!((q.mode, q.q.as_deref(), q.ep), (Mode::Search, Some("The Nightly Report 2026 10 05"), None));
        // Where the function takes them, the numbers go as the *arr sent them.
        let tv = caps(&[("tv-search", &["q", "season", "ep"])]);
        let q = fit(&daily, Some(&tv), Some("The Nightly Report")).unwrap();
        assert_eq!((q.q.as_deref(), q.ep.as_deref()), (Some("The Nightly Report"), Some("10/05")));
        // Numbers that name no episode are left out, not written down as one.
        let odd = fit(&query("t=tvsearch&q=x&season=1&ep=2-3"), Some(&plain), None).unwrap();
        assert_eq!((odd.q.as_deref(), odd.season, odd.ep), (Some("x"), None, None));
    }

    #[test]
    fn an_indexer_that_ignores_ids_is_searched_by_title_with_the_episode() {
        let c = caps(&[("search", &["q"]), ("tv-search", &["q", "season", "ep", "tvdbid", "imdbid", "tvmazeid"])]);
        let ignoring = effective(c.clone(), true);
        assert_eq!(ignoring.mode("tv-search").unwrap().params, ["q", "season", "ep"]);
        assert_eq!(effective(c.clone(), false), c, "unmarked caps stay as they are");
        let asked = query("t=tvsearch&tvdbid=900001&imdbid=9000001&season=2&ep=7");
        let q = fit(&asked, Some(&ignoring), Some("Mudlarks")).unwrap();
        assert_eq!(
            (q.mode, q.q.as_deref(), q.season.as_deref(), q.ep.as_deref(), q.tvdbid.as_deref(), q.imdbid.as_deref()),
            (Mode::TvSearch, Some("Mudlarks"), Some("2"), Some("7"), None, None)
        );
        assert!(fit(&asked, Some(&ignoring), None).is_none(), "no library title: not asked at all");
        // An anime episode by absolute number: the number alone would find any series' episode 8.
        let anime = fit(&query("t=tvsearch&q=08&tvdbid=900002"), Some(&ignoring), Some("The Distant Mages' Grove"));
        assert_eq!(anime.unwrap().q.as_deref(), Some("The Distant Mages' Grove 08"));
        // A text search the *arr made itself passes as it is.
        let text = query("t=tvsearch&q=mudlarks&season=2&ep=7");
        assert_eq!(fit(&text, Some(&ignoring), None), Some(text.clone()));
    }

    #[test]
    fn rss_and_unknown_caps_pass_unchanged() {
        let rss = query("t=movie&cat=2000");
        let c = caps(&[("movie-search", &["q"])]);
        assert_eq!(fit(&rss, Some(&c), None), Some(rss.clone()));
        let s = query("t=movie&tmdbid=603");
        assert_eq!(fit(&s, None, None), Some(s.clone()));
    }

    #[test]
    fn united_caps_offer_what_any_indexer_offers() {
        let mut a = caps(&[("search", &["q"]), ("movie-search", &["q", "imdbid"])]);
        a.categories =
            vec![Category { id: 2000, name: "Movies".into(), subs: vec![Sub { id: 2040, name: "HD".into() }] }];
        let mut b = caps(&[("movie-search", &["q", "tmdbid"]), ("tv-search", &["q", "tvdbid"])]);
        b.categories =
            vec![Category { id: 2000, name: "Movies".into(), subs: vec![Sub { id: 2045, name: "UHD".into() }] }];
        let u = unite(&[Some(a), Some(b)]);
        let names: Vec<&str> = u.modes.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["search", "tv-search", "movie-search"]);
        assert_eq!(u.mode("movie-search").unwrap().params, ["q", "imdbid", "tmdbid"]);
        assert_eq!(u.categories[0].subs.iter().map(|s| s.id).collect::<Vec<_>>(), [2040, 2045]);
        assert_eq!(unite(&[None]).mode("tv-search").unwrap().params, ["q", "season", "ep"]);
    }

    fn rel(guid: &str, date: &str) -> Release {
        Release {
            title: guid.into(),
            guid: guid.into(),
            link: String::new(),
            pub_date: Some(date.into()),
            size: 1,
            categories: vec![],
            comments: None,
            attrs: vec![],
        }
    }

    #[test]
    fn merged_pages_are_newest_first_and_guids_stay_apart() {
        let a = Page {
            offset: 0,
            total: 2,
            releases: vec![rel("x", "Mon, 19 Oct 2026 10:00:00 +0000"), rel("y", "Mon, 19 Oct 2026 08:00:00 +0000")],
        };
        let b = Page { offset: 0, total: 1, releases: vec![rel("x", "Mon, 19 Oct 2026 09:00:00 +0000")] };
        let m = merge(vec![(1, a), (2, b)]);
        let guids: Vec<&str> = m.releases.iter().map(|r| r.guid.as_str()).collect();
        assert_eq!(guids, ["x", "x#2", "y"]);
        assert_eq!(m.total, 3);
    }

    #[test]
    fn a_links_seeder_minimum_is_enforced() {
        let mut p = Page::default();
        for (g, s) in [("a", Some("0")), ("b", Some("5")), ("c", None)] {
            let mut r = rel(g, "x");
            if let Some(s) = s {
                r.attrs.push(("seeders".into(), s.into()));
            }
            p.releases.push(r);
        }
        assert_eq!(enforce_seeders(&mut p, 3), ["a"]);
        assert_eq!(p.releases.iter().map(|r| r.guid.as_str()).collect::<Vec<_>>(), ["b", "c"]);
    }
}
