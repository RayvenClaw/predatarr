//! The manual search's memory and workers (docs/specs/indexer-proxy.md §8.7): a search collects
//! every release of every chosen indexer in the background, keeps them in memory, and answers pages
//! of them sorted, filtered and text-searched, with facet counts.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};
use std::time::{Duration, Instant};

use tokio::task::AbortHandle;

use super::routes::search::{
    Dir, FacetValue, IndexerProgress, IndexerState, PasswordFilter, ReleasesQuery, SearchFacets, SearchRelease,
    SearchState, SearchStatus, SortKey,
};
use crate::db::indexers::{IndexerRow, RequestAdd};
use crate::indexers::params::Query;
use crate::indexers::relinfo::{self, ParsedRelease};
use crate::indexers::xml::Release;
use crate::indexers::{Indexers, combine, stats};
use crate::titles::normalize::{is_apostrophe, is_mark, plain};

/// Searches kept at once.
pub const MAX_SEARCHES: usize = 6;
/// A search nobody calls for this long is dropped.
pub const IDLE_TTL: Duration = Duration::from_secs(30 * 60);
/// Longest title and URL kept per release (bytes).
const MAX_TITLE: usize = 512;
const MAX_URL: usize = 2048;
/// Most entries of one filter list, and the longest `q`.
const MAX_LIST: usize = 200;
const MAX_Q: usize = 256;
const MAX_LIMIT: usize = 500;
const DEFAULT_LIMIT: usize = 50;
const MAX_GROUP_FACETS: usize = 30;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn read<T>(m: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    m.read().unwrap_or_else(|e| e.into_inner())
}

fn write<T>(m: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    m.write().unwrap_or_else(|e| e.into_inner())
}

// ---- what is collected ---------------------------------------------------------------------------

/// How far a search goes (the numbers of the spec, lowered by tests).
#[derive(Debug, Clone, Copy)]
pub struct CollectLimits {
    /// Pages per indexer.
    pub pages: u32,
    /// Releases per indexer.
    pub per_indexer: usize,
    /// Releases per search.
    pub max_rows: usize,
    /// Time per indexer.
    pub indexer_time: Duration,
    /// Time per page.
    pub page_time: Duration,
}

impl Default for CollectLimits {
    fn default() -> Self {
        CollectLimits {
            pages: 40,
            per_indexer: 20_000,
            max_rows: 100_000,
            indexer_time: Duration::from_secs(5 * 60),
            page_time: Duration::from_secs(25),
        }
    }
}

/// An indexer of a search.
#[derive(Debug, Clone)]
pub struct IndexerMeta {
    pub id: i64,
    pub name: String,
    pub name_lc: String,
    /// `usenet` or `torrent`.
    pub protocol: String,
}

impl IndexerMeta {
    pub fn new(id: i64, name: &str, protocol: &str) -> Self {
        IndexerMeta { id, name: name.to_owned(), name_lc: name.to_lowercase(), protocol: protocol.to_owned() }
    }
}

/// One release as kept in memory.
#[derive(Debug, Clone)]
pub struct Row {
    /// Index into the search's indexers.
    pub indexer: usize,
    pub title: String,
    /// The title as text search sees it ([`normalize`]).
    pub norm: String,
    pub group_lc: Option<String>,
    pub size: u64,
    pub published: Option<i64>,
    pub categories: Vec<u32>,
    pub category: Option<&'static str>,
    pub seeders: Option<i64>,
    pub peers: Option<i64>,
    pub grabs: Option<i64>,
    pub files: Option<i64>,
    pub passworded: Option<bool>,
    pub info_url: Option<String>,
    pub magnet_url: Option<String>,
    /// How much of the download counts toward the ratio (0 = freeleech, 0.5 = half), and the upload
    /// credit (2 = double); Torznab `downloadvolumefactor` and `uploadvolumefactor`.
    pub download_factor: Option<f64>,
    pub upload_factor: Option<f64>,
    /// The ratio and the seed time (seconds) the tracker asks for.
    pub min_ratio: Option<f64>,
    pub min_seed_time: Option<i64>,
    /// The indexer's tags, lower case, at most 8.
    pub tags: Vec<String>,
    /// The download costs nothing: factor 0, or tagged `freeleech`.
    pub freeleech: bool,
    pub download: Option<String>,
    pub parsed: ParsedRelease,
    /// A digest of the title's words: rows with the same one (and protocol and size) are one release
    /// on several indexers (`merge`).
    pub same: u64,
}

/// The digest of a title's words (`elsewhere::words`): `Some.Movie.2020` and `Some Movie 2020` agree.
pub fn same_key(title: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    crate::indexers::elsewhere::words(title).hash(&mut h);
    h.finish()
}

/// Title for text search: lower-case words with one space between them. Accents go (`é` is `e`, but
/// `ä ö ü ø` stay for [`starts`], having two spellings), apostrophes vanish, `&` is `and`, `+` stays
/// (`HDR10+`), and everything else that is no letter or digit is a space.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if is_apostrophe(c) || is_mark(c) {
            continue;
        }
        if c.is_alphanumeric() || c == '+' {
            for l in c.to_lowercase().filter(|l| !is_mark(*l)) {
                match l {
                    'ß' => out.push_str("ss"),
                    'å' => out.push('a'),
                    _ => match plain(l) {
                        Some(p) => out.push_str(p),
                        None => out.push(l),
                    },
                }
            }
            continue;
        }
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        if c == '&' {
            out.push_str("and ");
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// How a letter [`normalize`] keeps is written without it: `für` is `fur` or `fuer`.
fn spellings(c: char) -> &'static [&'static str] {
    match c {
        'ä' => &["ae", "a"],
        'ö' | 'ø' => &["oe", "o"],
        'ü' => &["ue", "u"],
        _ => &[],
    }
}

/// What is left of `t` after `w`, when it starts with it, in either spelling of an umlaut. With
/// `join` the spaces of `t` do not count.
fn starts<'t>(mut t: &'t str, mut w: &str, join: bool) -> Option<&'t str> {
    loop {
        let Some(wc) = w.chars().next() else { return Some(t) };
        let tc = t.chars().next()?;
        let (t_rest, w_rest) = (&t[tc.len_utf8()..], &w[wc.len_utf8()..]);
        if tc == wc {
            (t, w) = (t_rest, w_rest);
        } else if join && tc == ' ' {
            t = t_rest;
        } else {
            let of_title = spellings(tc).iter().filter_map(|s| starts(t_rest, w.strip_prefix(s)?, join));
            let of_word = spellings(wc).iter().filter_map(|s| starts(t.strip_prefix(s)?, w_rest, join));
            return of_title.chain(of_word).next();
        }
    }
}

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `movies`, `tv`, … from the main category of a Newznab id (1xxx console … 8xxx other).
pub fn category_name(categories: &[u32]) -> Option<&'static str> {
    categories.iter().find_map(|c| {
        Some(match c / 1000 {
            1 => "console",
            2 => "movies",
            3 => "audio",
            4 => "pc",
            5 => "tv",
            6 => "xxx",
            7 => "books",
            8 => "other",
            _ => return None,
        })
    })
}

fn attr<'a>(r: &'a Release, name: &str) -> Option<&'a str> {
    r.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn count(r: &Release, name: &str) -> Option<i64> {
    attr(r, name).and_then(|v| v.trim().parse::<i64>().ok()).filter(|n| *n >= 0)
}

/// A ratio or volume factor an indexer reports: a number from 0 to 1000, else not believed.
fn factor(r: &Release, name: &str) -> Option<f64> {
    attr(r, name).and_then(|v| v.trim().parse::<f64>().ok()).filter(|n| n.is_finite() && (0.0..=1000.0).contains(n))
}

/// Most tags a release shows, and the longest one.
const MAX_TAGS: usize = 8;
const MAX_TAG: usize = 32;

/// The indexer's tags of a release: lower case, trimmed, letters, digits and `-_. ` only, no repeats.
fn tags_of(r: &Release) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (k, v) in &r.attrs {
        if k != "tag" {
            continue;
        }
        let t = v.trim().to_lowercase();
        let fits = !t.is_empty()
            && t.chars().count() <= MAX_TAG
            && t.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '));
        if fits && !out.contains(&t) && out.len() < MAX_TAGS {
            out.push(t);
        }
    }
    out
}

/// A release of an indexer's answer as a row; `download` is the minted link, if one could be made.
pub fn to_row(indexer: usize, r: Release, download: Option<String>) -> Row {
    let title = cut(&r.title, MAX_TITLE).to_owned();
    let parsed = relinfo::parse(&title);
    let download_factor = factor(&r, "downloadvolumefactor");
    let tags = tags_of(&r);
    let freeleech = download_factor.is_some_and(|f| f <= 0.0) || tags.iter().any(|t| t == "freeleech");
    let published = Some(combine::published(&r)).filter(|t| *t > 0);
    // Links the browser opens on a click: an indexer must not pick the application that handles them.
    let link = |s: &str, schemes: &[&str]| {
        let fits = !s.is_empty() && s.len() <= MAX_URL;
        (fits && url::Url::parse(s).is_ok_and(|u| schemes.contains(&u.scheme()))).then(|| s.to_owned())
    };
    Row {
        indexer,
        norm: normalize(&title),
        group_lc: parsed.group.as_ref().map(|g| g.to_lowercase()),
        size: r.size,
        published,
        category: category_name(&r.categories),
        seeders: count(&r, "seeders"),
        peers: count(&r, "peers"),
        grabs: count(&r, "grabs"),
        files: count(&r, "files"),
        passworded: attr(&r, "password").and_then(|v| v.trim().parse::<i64>().ok()).map(|n| n > 0),
        info_url: r.comments.as_deref().and_then(|s| link(s, &["http", "https"])),
        magnet_url: attr(&r, "magneturl").and_then(|s| link(s, &["magnet"])),
        download_factor,
        upload_factor: factor(&r, "uploadvolumefactor"),
        min_ratio: factor(&r, "minimumratio"),
        min_seed_time: count(&r, "minimumseedtime").filter(|s| *s <= 315_360_000),
        tags,
        freeleech,
        download,
        categories: r.categories,
        parsed,
        same: same_key(&title),
        title,
    }
}

// ---- asking for a page ---------------------------------------------------------------------------

/// Shorter words are not looked for across a title's spaces: too many would be found by chance.
const JOIN_MIN: usize = 4;

/// One word or phrase of a text query, normalised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    text: String,
    /// The same without its spaces, to find `WEB-DL` by `webdl` and `WEBDL` by `web-dl`. `None` for
    /// a quoted phrase, a short word and a bare number (`2024` is not `20.24`).
    joined: Option<String>,
}

impl Term {
    fn new(raw: &str, quoted: bool) -> Option<Term> {
        let text = normalize(raw);
        if text.is_empty() {
            return None;
        }
        let joined = Some(text.replace(' ', ""))
            .filter(|j| !quoted && j.chars().count() >= JOIN_MIN && j.chars().any(char::is_alphabetic));
        Some(Term { text, joined })
    }

    /// Whether the term is anywhere in the title, also inside a word (`bread` in `Gingerbread`). Across
    /// spaces only whole words count, so `them` is not found in `The Matrix`.
    fn is_in(&self, norm: &str) -> bool {
        let inside = |w: &str| {
            norm.contains(w)
                || (!(norm.is_ascii() && w.is_ascii())
                    && norm.char_indices().any(|(i, _)| starts(&norm[i..], w, false).is_some()))
        };
        if inside(&self.text) {
            return true;
        }
        let Some(joined) = &self.joined else { return false };
        (joined.len() < self.text.len() && inside(joined))
            || std::iter::once(0)
                .chain(norm.match_indices(' ').map(|(i, _)| i + 1))
                .any(|i| starts(&norm[i..], joined, true).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')))
    }
}

/// The words of a text query: all of `include` must be somewhere in the title, in any order, and
/// none of `exclude`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Text {
    pub include: Vec<Term>,
    pub exclude: Vec<Term>,
}

/// A double quote, also as a phone's keyboard writes it.
fn is_quote(c: char) -> bool {
    matches!(c, '"' | '“' | '”' | '„' | '‟')
}

impl Text {
    /// Words, `"quoted phrases"` and `-word` / `-"phrase"` exclusions.
    pub fn parse(q: &str) -> Text {
        let mut t = Text::default();
        let mut chars = q.chars().peekable();
        loop {
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            let Some(&first) = chars.peek() else { break };
            // Phones turn a dash into a longer one.
            let negated = matches!(first, '-' | '–' | '—' | '−');
            if negated {
                chars.next();
            }
            let mut word = String::new();
            let quoted = chars.peek().copied().is_some_and(is_quote);
            if quoted {
                chars.next();
                for c in chars.by_ref() {
                    if is_quote(c) {
                        break;
                    }
                    word.push(c);
                }
            } else {
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() {
                        break;
                    }
                    word.push(c);
                    chars.next();
                }
            }
            let Some(term) = Term::new(&word, quoted) else { continue };
            if negated { t.exclude.push(term) } else { t.include.push(term) }
        }
        t
    }

    fn matches(&self, norm: &str) -> bool {
        self.include.iter().all(|w| w.is_in(norm)) && !self.exclude.iter().any(|w| w.is_in(norm))
    }
}

/// Every filter of the releases query; an empty set matches nothing.
#[derive(Debug, Default)]
pub struct Filters {
    pub indexers: Option<HashSet<i64>>,
    pub protocols: Option<HashSet<String>>,
    pub resolutions: Option<HashSet<u32>>,
    pub sources: Option<HashSet<String>>,
    pub codecs: Option<HashSet<String>>,
    pub audios: Option<HashSet<String>>,
    pub hdrs: Option<HashSet<String>>,
    pub groups: Option<HashSet<String>>,
    pub categories: Option<HashSet<String>>,
    pub languages: Option<HashSet<String>>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Oldest accepted publication time (Unix seconds); an undated release does not pass.
    pub published_after: Option<i64>,
    pub min_seeders: Option<i64>,
    pub min_grabs: Option<i64>,
    pub password: PasswordFilter,
    pub playable: bool,
    /// Only releases whose download costs nothing.
    pub freeleech: bool,
    /// At most this share of the download counts; a release that does not say does not pass.
    pub max_download_factor: Option<f64>,
    /// Any of these tags.
    pub tags: Option<HashSet<String>>,
}

pub struct Params {
    pub text: Text,
    pub sort: SortKey,
    pub dir: Dir,
    pub offset: usize,
    pub limit: usize,
    pub filters: Filters,
    /// One row per release: its copies on other indexers go with it (`Outcome::copies`).
    pub merge: bool,
}

fn list(v: &Option<String>) -> Result<Option<Vec<String>>, &'static str> {
    let Some(v) = v.as_deref() else { return Ok(None) };
    let items: Vec<String> = v.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    if items.len() > MAX_LIST || items.iter().any(|s| s.len() > 128) {
        return Err("A filter list is too long.");
    }
    Ok((!items.is_empty()).then_some(items))
}

fn set(v: &Option<String>) -> Result<Option<HashSet<String>>, &'static str> {
    Ok(list(v)?.map(|l| l.into_iter().collect()))
}

/// The default direction of a column: numbers and dates newest or biggest first, text A to Z.
fn default_dir(key: SortKey) -> Dir {
    match key {
        SortKey::Published
        | SortKey::Size
        | SortKey::Grabs
        | SortKey::Seeders
        | SortKey::Peers
        | SortKey::Files
        | SortKey::Resolution
        | SortKey::Year => Dir::Desc,
        _ => Dir::Asc,
    }
}

impl Params {
    /// Validates the query parameters; `now` is Unix seconds (for `max_age`).
    pub fn from_query(q: &ReleasesQuery, now: i64) -> Result<Params, &'static str> {
        let text = match q.q.as_deref() {
            None => Text::default(),
            Some(s) if s.chars().count() > MAX_Q => {
                return Err("The text to search for is longer than 256 characters.");
            }
            Some(s) => Text::parse(s),
        };
        let sort = match q.sort.as_deref() {
            None => SortKey::Published,
            Some(s) => SortKey::parse(s).ok_or("Unknown sort column.")?,
        };
        let dir = match q.dir.as_deref() {
            None => default_dir(sort),
            Some(s) => Dir::parse(s).ok_or("The direction is asc or desc.")?,
        };
        let limit = q.limit.unwrap_or(DEFAULT_LIMIT);
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err("The page size is 1 to 500.");
        }
        let password = match q.password.as_deref() {
            None => PasswordFilter::Any,
            Some(s) => PasswordFilter::parse(s).ok_or("The password filter is any, no or yes.")?,
        };
        let filters = Filters {
            indexers: list(&q.indexer)?.map(|l| l.iter().filter_map(|s| s.parse::<i64>().ok()).collect()),
            protocols: set(&q.protocol)?,
            resolutions: list(&q.resolution)?
                .map(|l| l.iter().filter_map(|s| s.trim_end_matches(['p', 'i']).parse::<u32>().ok()).collect()),
            sources: set(&q.source)?,
            codecs: set(&q.codec)?,
            audios: set(&q.audio)?,
            hdrs: set(&q.hdr)?,
            groups: set(&q.group)?,
            categories: set(&q.category)?,
            languages: set(&q.language)?,
            min_size: q.min_size,
            max_size: q.max_size,
            published_after: q.max_age.map(|d| now.saturating_sub(i64::from(d).saturating_mul(86_400))),
            min_seeders: q.min_seeders,
            min_grabs: q.min_grabs,
            password,
            playable: q.playable == Some(true),
            freeleech: q.freeleech == Some(true),
            max_download_factor: match q.max_download_factor {
                None => None,
                Some(f) if f.is_finite() && (0.0..=10.0).contains(&f) => Some(f),
                Some(_) => return Err("The download factor is 0 to 10."),
            },
            tags: set(&q.tag)?,
        };
        Ok(Params { text, sort, dir, offset: q.offset.unwrap_or(0), limit, filters, merge: q.merge == Some(true) })
    }
}

// ---- the engine ----------------------------------------------------------------------------------

const B_INDEXER: u16 = 1;
const B_PROTOCOL: u16 = 1 << 1;
const B_RESOLUTION: u16 = 1 << 2;
const B_SOURCE: u16 = 1 << 3;
const B_CODEC: u16 = 1 << 4;
const B_AUDIO: u16 = 1 << 5;
const B_HDR: u16 = 1 << 6;
const B_CATEGORY: u16 = 1 << 7;
const B_LANGUAGE: u16 = 1 << 8;
const B_GROUP: u16 = 1 << 9;
const B_TAG: u16 = 1 << 10;
/// Text, size, age, seeders, grabs, password and playable: always counted, never a facet.
const B_OTHER: u16 = 1 << 15;

fn in_set(set: &Option<HashSet<String>>, v: Option<&str>) -> bool {
    match set {
        None => true,
        Some(s) => v.is_some_and(|v| s.contains(v)),
    }
}

impl Filters {
    /// The filters the row fails, as bits.
    fn failed(&self, text: &Text, r: &Row, meta: &IndexerMeta) -> u16 {
        let mut m = 0u16;
        if self.indexers.as_ref().is_some_and(|s| !s.contains(&meta.id)) {
            m |= B_INDEXER;
        }
        if !in_set(&self.protocols, Some(&meta.protocol)) {
            m |= B_PROTOCOL;
        }
        if self.resolutions.as_ref().is_some_and(|s| !r.parsed.resolution.is_some_and(|v| s.contains(&v))) {
            m |= B_RESOLUTION;
        }
        if !in_set(&self.sources, r.parsed.source.as_deref()) {
            m |= B_SOURCE;
        }
        if !in_set(&self.codecs, r.parsed.codec.as_deref()) {
            m |= B_CODEC;
        }
        if !in_set(&self.audios, r.parsed.audio.as_deref()) {
            m |= B_AUDIO;
        }
        if !in_set(&self.hdrs, r.parsed.hdr.as_deref()) {
            m |= B_HDR;
        }
        if !in_set(&self.categories, r.category) {
            m |= B_CATEGORY;
        }
        if !in_set(&self.groups, r.group_lc.as_deref()) {
            m |= B_GROUP;
        }
        if self.languages.as_ref().is_some_and(|s| !r.parsed.languages.iter().any(|l| s.contains(l.as_str()))) {
            m |= B_LANGUAGE;
        }
        if self.tags.as_ref().is_some_and(|s| !r.tags.iter().any(|t| s.contains(t.as_str()))) {
            m |= B_TAG;
        }
        let other_fails = !text.matches(&r.norm)
            || self.min_size.is_some_and(|v| r.size < v)
            || self.max_size.is_some_and(|v| r.size > v)
            || self.published_after.is_some_and(|t| r.published.is_none_or(|p| p < t))
            || self.min_seeders.is_some_and(|v| r.seeders.is_none_or(|s| s < v))
            || self.min_grabs.is_some_and(|v| r.grabs.is_none_or(|g| g < v))
            || (self.password == PasswordFilter::No && r.passworded == Some(true))
            || (self.password == PasswordFilter::Yes && r.passworded != Some(true))
            || (self.playable && !(meta.protocol == "usenet" && r.download.is_some()))
            || (self.freeleech && !r.freeleech)
            || self.max_download_factor.is_some_and(|f| r.download_factor.is_none_or(|d| d > f));
        if other_fails {
            m |= B_OTHER;
        }
        m
    }
}

fn cmp_opt<T: Ord>(a: Option<T>, b: Option<T>, dir: Dir) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => {
            if dir == Dir::Asc {
                x.cmp(&y)
            } else {
                y.cmp(&x)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn cmp_val<T: Ord>(a: T, b: T, dir: Dir) -> Ordering {
    if dir == Dir::Asc { a.cmp(&b) } else { b.cmp(&a) }
}

/// The order of two rows by a column, then by publication (newest first), title and position.
fn compare(key: SortKey, dir: Dir, metas: &[IndexerMeta], rows: &[Row], a: u32, b: u32) -> Ordering {
    let (Some(x), Some(y)) = (rows.get(a as usize), rows.get(b as usize)) else { return Ordering::Equal };
    let name = |r: &Row| metas.get(r.indexer).map(|m| m.name_lc.as_str());
    let proto = |r: &Row| metas.get(r.indexer).map(|m| m.protocol.as_str());
    let primary = match key {
        SortKey::Published => cmp_opt(x.published, y.published, dir),
        SortKey::Title => cmp_val(&x.norm, &y.norm, dir),
        SortKey::Indexer => cmp_val(name(x), name(y), dir),
        SortKey::Protocol => cmp_val(proto(x), proto(y), dir),
        SortKey::Size => cmp_val(x.size, y.size, dir),
        SortKey::Grabs => cmp_opt(x.grabs, y.grabs, dir),
        SortKey::Seeders => cmp_opt(x.seeders, y.seeders, dir),
        SortKey::Peers => cmp_opt(x.peers, y.peers, dir),
        SortKey::Files => cmp_opt(x.files, y.files, dir),
        SortKey::Resolution => cmp_opt(x.parsed.resolution, y.parsed.resolution, dir),
        SortKey::Source => cmp_opt(x.parsed.source.as_deref(), y.parsed.source.as_deref(), dir),
        SortKey::Codec => cmp_opt(x.parsed.codec.as_deref(), y.parsed.codec.as_deref(), dir),
        SortKey::Audio => cmp_opt(x.parsed.audio.as_deref(), y.parsed.audio.as_deref(), dir),
        SortKey::Group => cmp_opt(x.group_lc.as_deref(), y.group_lc.as_deref(), dir),
        SortKey::Year => cmp_opt(x.parsed.year, y.parsed.year, dir),
        SortKey::Category => cmp_opt(x.category, y.category, dir),
    };
    primary
        .then_with(|| cmp_opt(x.published, y.published, Dir::Desc))
        .then_with(|| x.norm.cmp(&y.norm))
        .then_with(|| a.cmp(&b))
}

/// What a page query found.
pub struct Outcome {
    pub matched: usize,
    /// Row positions of the page.
    pub page: Vec<u32>,
    pub facets: SearchFacets,
    /// With `merge`: per row of the page, the other rows that are the same release.
    pub copies: HashMap<u32, Vec<u32>>,
}

/// Folds copies of one release into the first of them: the same title words, the same protocol, a
/// size within the tolerance of `elsewhere`, each on another indexer. `matched` is in row order,
/// so the first copy found stays and keeps its place.
fn merge_copies(rows: &[Row], metas: &[IndexerMeta], matched: Vec<u32>) -> (Vec<u32>, HashMap<u32, Vec<u32>>) {
    let mut firsts: HashMap<(u64, &str), Vec<u32>> = HashMap::new();
    let mut copies: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut kept = Vec::with_capacity(matched.len());
    for i in matched {
        let Some(r) = rows.get(i as usize) else { continue };
        let protocol = metas.get(r.indexer).map_or("", |m| m.protocol.as_str());
        let firsts = firsts.entry((r.same, protocol)).or_default();
        let home = firsts.iter().copied().find(|&f| {
            let Some(first) = rows.get(f as usize) else { return false };
            let others = copies.get(&f).map_or(&[][..], Vec::as_slice);
            crate::indexers::elsewhere::sizes_match(first.size, r.size)
                && first.indexer != r.indexer
                && others.iter().all(|&o| rows.get(o as usize).is_none_or(|o| o.indexer != r.indexer))
        });
        match home {
            Some(f) => copies.entry(f).or_default().push(i),
            None => {
                firsts.push(i);
                kept.push(i);
            }
        }
    }
    (kept, copies)
}

#[derive(Default)]
struct Tally<'a> {
    indexers: HashMap<usize, usize>,
    protocols: HashMap<&'a str, usize>,
    resolutions: HashMap<u32, usize>,
    sources: HashMap<&'a str, usize>,
    codecs: HashMap<&'a str, usize>,
    audios: HashMap<&'a str, usize>,
    hdrs: HashMap<&'a str, usize>,
    categories: HashMap<&'static str, usize>,
    languages: HashMap<&'a str, usize>,
    /// Lower-case group: (count, the spelling first seen).
    groups: HashMap<&'a str, (usize, &'a str)>,
    tags: HashMap<&'a str, usize>,
}

fn bump<K: std::hash::Hash + Eq>(m: &mut HashMap<K, usize>, k: K) {
    *m.entry(k).or_insert(0) += 1;
}

fn facet(counts: impl IntoIterator<Item = (String, String, usize)>, cap: Option<usize>) -> Vec<FacetValue> {
    let mut v: Vec<FacetValue> =
        counts.into_iter().map(|(value, label, count)| FacetValue { value, label, count }).collect();
    v.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)).then_with(|| a.value.cmp(&b.value)));
    if let Some(cap) = cap {
        v.truncate(cap);
    }
    v
}

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

pub fn source_label(v: &str) -> String {
    match v {
        "bluray" => "BluRay".into(),
        "web-dl" => "WEB-DL".into(),
        "webrip" => "WEBRip".into(),
        "hdtv" => "HDTV".into(),
        "dvd" => "DVD".into(),
        "cam" => "CAM".into(),
        "vhs" => "VHS".into(),
        other => title_case(other),
    }
}

pub fn codec_label(v: &str) -> String {
    match v {
        "h264" => "H.264".into(),
        "h265" => "H.265".into(),
        "av1" => "AV1".into(),
        "xvid" => "XviD".into(),
        "mpeg2" => "MPEG-2".into(),
        "vc1" => "VC-1".into(),
        other => other.to_uppercase(),
    }
}

pub fn audio_label(v: &str) -> String {
    match v {
        "atmos" => "Atmos".into(),
        "truehd" => "TrueHD".into(),
        "dts-hd" => "DTS-HD".into(),
        "dts" => "DTS".into(),
        "ddp" => "DD+".into(),
        "ac3" => "AC3".into(),
        "aac" => "AAC".into(),
        "flac" => "FLAC".into(),
        "opus" => "Opus".into(),
        "mp3" => "MP3".into(),
        other => other.to_uppercase(),
    }
}

pub fn hdr_label(v: &str) -> String {
    match v {
        "dv" => "Dolby Vision".into(),
        "hdr10+" => "HDR10+".into(),
        "hdr10" => "HDR10".into(),
        "hdr" => "HDR".into(),
        "hlg" => "HLG".into(),
        other => other.to_uppercase(),
    }
}

pub fn category_label(v: &str) -> String {
    match v {
        "movies" => "Movies".into(),
        "tv" => "TV".into(),
        "audio" => "Audio".into(),
        "pc" => "PC".into(),
        "console" => "Console".into(),
        "xxx" => "XXX".into(),
        "books" => "Books".into(),
        other => title_case(other),
    }
}

fn protocol_label(v: &str) -> String {
    match v {
        "usenet" => "Usenet".into(),
        "torrent" => "Torrent".into(),
        other => title_case(other),
    }
}

/// Filters, sorts and pages the rows and counts the facets: one pass computes, per row, which
/// filters it fails; a row counts for a facet when it fails nothing but (possibly) that facet's own.
pub fn run(rows: &[Row], metas: &[IndexerMeta], p: &Params) -> Outcome {
    let mut matched: Vec<u32> = Vec::new();
    let mut t = Tally::default();
    for (i, r) in rows.iter().enumerate() {
        let Some(meta) = metas.get(r.indexer) else { continue };
        let m = p.filters.failed(&p.text, r, meta);
        let ok_but = |bit: u16| m & !bit == 0;
        if m == 0 {
            matched.push(i as u32);
        }
        if m & !B_INDEXER == 0 {
            bump(&mut t.indexers, r.indexer);
        }
        if ok_but(B_PROTOCOL) {
            bump(&mut t.protocols, meta.protocol.as_str());
        }
        if ok_but(B_RESOLUTION)
            && let Some(v) = r.parsed.resolution
        {
            bump(&mut t.resolutions, v);
        }
        if ok_but(B_SOURCE)
            && let Some(v) = r.parsed.source.as_deref()
        {
            bump(&mut t.sources, v);
        }
        if ok_but(B_CODEC)
            && let Some(v) = r.parsed.codec.as_deref()
        {
            bump(&mut t.codecs, v);
        }
        if ok_but(B_AUDIO)
            && let Some(v) = r.parsed.audio.as_deref()
        {
            bump(&mut t.audios, v);
        }
        if ok_but(B_HDR)
            && let Some(v) = r.parsed.hdr.as_deref()
        {
            bump(&mut t.hdrs, v);
        }
        if ok_but(B_CATEGORY)
            && let Some(v) = r.category
        {
            bump(&mut t.categories, v);
        }
        if ok_but(B_LANGUAGE) {
            for l in &r.parsed.languages {
                bump(&mut t.languages, l.as_str());
            }
        }
        if ok_but(B_TAG) {
            for tag in &r.tags {
                bump(&mut t.tags, tag.as_str());
            }
        }
        if ok_but(B_GROUP)
            && let (Some(lc), Some(orig)) = (r.group_lc.as_deref(), r.parsed.group.as_deref())
        {
            t.groups.entry(lc).or_insert((0, orig)).0 += 1;
        }
    }

    let (mut matched, mut copies) =
        if p.merge { merge_copies(rows, metas, matched) } else { (matched, HashMap::new()) };
    let n = matched.len();
    let (key, dir) = (p.sort, p.dir);
    // Only the rows up to the end of the page need their order: pick them in linear time, sort those.
    // The comparison is a total order (the position breaks every tie), so the result is the same as
    // sorting everything.
    let upto = p.offset.saturating_add(p.limit);
    let by = |a: &u32, b: &u32| compare(key, dir, metas, rows, *a, *b);
    if upto < matched.len() {
        if upto > 0 {
            matched.select_nth_unstable_by(upto - 1, by);
        }
        matched.truncate(upto);
    }
    matched.sort_unstable_by(by);
    let page: Vec<u32> = matched.into_iter().skip(p.offset).take(p.limit).collect();

    let facets = SearchFacets {
        indexers: facet(
            t.indexers.iter().filter_map(|(i, c)| metas.get(*i).map(|m| (m.id.to_string(), m.name.clone(), *c))),
            None,
        ),
        protocols: facet(t.protocols.iter().map(|(v, c)| ((*v).to_owned(), protocol_label(v), *c)), None),
        resolutions: facet(t.resolutions.iter().map(|(v, c)| (v.to_string(), format!("{v}p"), *c)), None),
        sources: facet(t.sources.iter().map(|(v, c)| ((*v).to_owned(), source_label(v), *c)), None),
        codecs: facet(t.codecs.iter().map(|(v, c)| ((*v).to_owned(), codec_label(v), *c)), None),
        audios: facet(t.audios.iter().map(|(v, c)| ((*v).to_owned(), audio_label(v), *c)), None),
        hdrs: facet(t.hdrs.iter().map(|(v, c)| ((*v).to_owned(), hdr_label(v), *c)), None),
        categories: facet(t.categories.iter().map(|(v, c)| ((*v).to_owned(), category_label(v), *c)), None),
        languages: facet(t.languages.iter().map(|(v, c)| ((*v).to_owned(), title_case(v), *c)), None),
        groups: facet(
            t.groups.iter().map(|(v, (c, orig))| ((*v).to_owned(), (*orig).to_owned(), *c)),
            Some(MAX_GROUP_FACETS),
        ),
        tags: facet(t.tags.iter().map(|(v, c)| ((*v).to_owned(), (*v).to_owned(), *c)), Some(MAX_GROUP_FACETS)),
    };
    copies.retain(|k, _| page.contains(k));
    Outcome { matched: n, page, facets, copies }
}

/// A row as the API shows it.
pub fn to_release(id: u32, r: &Row, metas: &[IndexerMeta]) -> SearchRelease {
    let (indexer_id, indexer, protocol) =
        metas.get(r.indexer).map_or((0, String::new(), String::new()), |m| (m.id, m.name.clone(), m.protocol.clone()));
    SearchRelease {
        id,
        indexer_id,
        indexer,
        protocol,
        title: r.title.clone(),
        size: r.size,
        published: r.published,
        categories: r.categories.clone(),
        category: r.category.map(str::to_owned),
        seeders: r.seeders,
        peers: r.peers,
        grabs: r.grabs,
        files: r.files,
        passworded: r.passworded,
        info_url: r.info_url.clone(),
        magnet_url: r.magnet_url.clone(),
        freeleech: r.freeleech,
        download_factor: r.download_factor,
        upload_factor: r.upload_factor,
        min_ratio: r.min_ratio,
        min_seed_time: r.min_seed_time,
        tags: r.tags.clone(),
        download: r.download.clone(),
        parsed: r.parsed.clone(),
        watched: false,
        copies: Vec::new(),
        images: None,
    }
}

// ---- searches and their store --------------------------------------------------------------------

struct Progress {
    state: IndexerState,
    origin: Option<String>,
    error: Option<String>,
    pages: u32,
    releases: usize,
    reported_total: Option<u64>,
    more: bool,
    started: Option<Instant>,
    /// Milliseconds when the indexer stopped.
    ms: i64,
}

impl Progress {
    fn new(state: IndexerState, error: Option<&str>) -> Self {
        Progress {
            state,
            origin: None,
            error: error.map(str::to_owned),
            pages: 0,
            releases: 0,
            reported_total: None,
            more: false,
            started: None,
            ms: 0,
        }
    }
}

/// One search: its indexers, the releases so far and how each indexer is doing.
pub struct Search {
    pub id: String,
    pub started: i64,
    /// Only the cached answers were read; no indexer was asked.
    pub cache_only: bool,
    pub metas: Vec<IndexerMeta>,
    state: Mutex<(SearchState, Option<i64>)>,
    rows: RwLock<Vec<Row>>,
    progress: Mutex<Vec<Progress>>,
    touched: Mutex<Instant>,
    task: Mutex<Option<AbortHandle>>,
    cancelled: AtomicBool,
}

impl Search {
    fn touch(&self) {
        *lock(&self.touched) = Instant::now();
    }

    pub fn rows(&self) -> RwLockReadGuard<'_, Vec<Row>> {
        read(&self.rows)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(AtomicOrdering::Relaxed)
    }

    fn finish(&self) {
        let mut s = lock(&self.state);
        if s.0 == SearchState::Running {
            *s = (SearchState::Done, Some(crate::now()));
        }
    }

    /// Stops the work and marks the search cancelled.
    fn cancel(&self) {
        self.cancelled.store(true, AtomicOrdering::Relaxed);
        {
            let mut s = lock(&self.state);
            if s.0 == SearchState::Running {
                *s = (SearchState::Cancelled, Some(crate::now()));
            }
        }
        if let Some(h) = lock(&self.task).take() {
            h.abort();
        }
        // An indexer that was still working stops here, with what it had.
        for p in lock(&self.progress).iter_mut() {
            if matches!(p.state, IndexerState::Running | IndexerState::Waiting) {
                p.state = IndexerState::Done;
                p.error = Some("cancelled".to_owned());
                p.more = true;
                if let Some(s) = p.started {
                    p.ms = stats::millis(s.elapsed());
                }
            }
        }
    }

    pub fn status(&self) -> SearchStatus {
        let (state, finished) = *lock(&self.state);
        let progress = lock(&self.progress);
        let indexers = self
            .metas
            .iter()
            .zip(progress.iter())
            .map(|(m, p)| IndexerProgress {
                id: m.id,
                name: m.name.clone(),
                protocol: m.protocol.clone(),
                state: p.state,
                origin: p.origin.clone(),
                error: p.error.clone(),
                pages: p.pages,
                releases: p.releases,
                reported_total: p.reported_total,
                more: p.more,
                ms: match (p.state, p.started) {
                    (IndexerState::Running, Some(s)) => stats::millis(s.elapsed()),
                    _ => p.ms,
                },
            })
            .collect();
        SearchStatus {
            id: self.id.clone(),
            state,
            started: self.started,
            finished,
            cache_only: self.cache_only,
            total: read(&self.rows).len(),
            indexers,
        }
    }

    fn update(&self, idx: usize, f: impl FnOnce(&mut Progress)) {
        if let Some(p) = lock(&self.progress).get_mut(idx) {
            f(p);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateError {
    /// Every slot holds a search that is still running.
    Busy,
}

#[derive(Debug, Clone, Copy)]
struct Config {
    max_searches: usize,
    ttl: Duration,
    limits: CollectLimits,
}

/// The searches in memory.
pub struct SearchStore {
    searches: Mutex<HashMap<String, Arc<Search>>>,
    config: Mutex<Config>,
    sweeper: AtomicBool,
}

impl SearchStore {
    pub fn new() -> Arc<Self> {
        Arc::new(SearchStore {
            searches: Mutex::new(HashMap::new()),
            config: Mutex::new(Config { max_searches: MAX_SEARCHES, ttl: IDLE_TTL, limits: CollectLimits::default() }),
            sweeper: AtomicBool::new(false),
        })
    }

    /// Lowers the limits (tests): how many searches, how long idle, how far a search goes.
    #[doc(hidden)]
    pub fn configure(&self, max_searches: usize, ttl: Duration, limits: CollectLimits) {
        *lock(&self.config) = Config { max_searches, ttl, limits };
    }

    pub fn limits(&self) -> CollectLimits {
        lock(&self.config).limits
    }

    fn evict_expired(&self) {
        let ttl = lock(&self.config).ttl;
        let gone: Vec<Arc<Search>> = {
            let mut map = lock(&self.searches);
            let ids: Vec<String> =
                map.iter().filter(|(_, s)| lock(&s.touched).elapsed() > ttl).map(|(k, _)| k.clone()).collect();
            ids.iter().filter_map(|k| map.remove(k)).collect()
        };
        for s in gone {
            s.cancel();
        }
    }

    /// The search, with its idle time reset; `None` when unknown or expired.
    pub fn get(&self, id: &str) -> Option<Arc<Search>> {
        self.evict_expired();
        let s = lock(&self.searches).get(id).cloned()?;
        s.touch();
        Some(s)
    }

    /// Stops a running search and keeps what it collected; `None` when unknown. A search that is
    /// already finished is left as it is.
    pub fn stop(&self, id: &str) -> Option<Arc<Search>> {
        let s = self.get(id)?;
        s.cancel();
        Some(s)
    }

    /// Stops and drops a search.
    pub fn remove(&self, id: &str) -> bool {
        let s = lock(&self.searches).remove(id);
        match s {
            Some(s) => {
                s.cancel();
                true
            }
            None => false,
        }
    }

    /// Makes room (finished searches oldest first) and registers a new search; `skipped` are the
    /// indexers that cannot search this way, in `metas` order; `cache_only` marks a search of the cache.
    pub fn create(
        self: &Arc<Self>,
        metas: Vec<IndexerMeta>,
        skipped: &[bool],
        cache_only: bool,
    ) -> Result<Arc<Search>, CreateError> {
        self.evict_expired();
        let cfg = *lock(&self.config);
        let mut dropped: Vec<Arc<Search>> = Vec::new();
        let search = {
            let mut map = lock(&self.searches);
            while map.len() >= cfg.max_searches {
                let oldest = map
                    .iter()
                    .filter(|(_, s)| lock(&s.state).0 != SearchState::Running)
                    .min_by_key(|(_, s)| s.started)
                    .map(|(k, _)| k.clone());
                match oldest.and_then(|k| map.remove(&k)) {
                    Some(s) => dropped.push(s),
                    None => return Err(CreateError::Busy),
                }
            }
            let id = crate::hex::encode(crate::secrets::random_bytes::<16>());
            let progress = metas
                .iter()
                .enumerate()
                .map(|(i, _)| {
                    if skipped.get(i).copied().unwrap_or(false) {
                        Progress::new(IndexerState::Skipped, Some("not_supported"))
                    } else {
                        Progress::new(IndexerState::Waiting, None)
                    }
                })
                .collect();
            let s = Arc::new(Search {
                id: id.clone(),
                started: crate::now(),
                cache_only,
                metas,
                state: Mutex::new((SearchState::Running, None)),
                rows: RwLock::new(Vec::new()),
                progress: Mutex::new(progress),
                touched: Mutex::new(Instant::now()),
                task: Mutex::new(None),
                cancelled: AtomicBool::new(false),
            });
            map.insert(id, Arc::clone(&s));
            s
        };
        for s in dropped {
            s.cancel();
        }
        self.start_sweeper();
        Ok(search)
    }

    /// One background task per store drops what nobody asks for any more, so an idle search's
    /// releases do not sit in memory until the next search.
    fn start_sweeper(self: &Arc<Self>) {
        if self.sweeper.swap(true, AtomicOrdering::Relaxed) {
            return;
        }
        let weak: Weak<SearchStore> = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let Some(store) = weak.upgrade() else { break };
                store.evict_expired();
            }
        });
    }
}

// ---- the collector -------------------------------------------------------------------------------

/// What one indexer is asked: its row, its position among the search's indexers, the query fitted
/// to it and the page size its caps allow.
pub struct Job {
    pub ix: IndexerRow,
    pub idx: usize,
    pub query: Query,
    pub page_size: u32,
    /// No text and no id: the newest releases, one page, not everything the indexer has.
    pub browse: bool,
    /// Read the indexer's cached answers with this instead of asking it.
    pub from_cache: Option<Arc<CacheMatch>>,
}

/// The page size to ask for: the caps' `max` within 50 to 500, 100 when unknown.
pub fn page_size(caps_max: Option<u32>) -> u32 {
    caps_max.filter(|m| *m > 0).map_or(100, |m| m.clamp(50, 500))
}

/// Starts collecting in the background; the search's task handle is kept for cancelling.
pub fn spawn(search: &Arc<Search>, indexers: &Arc<Indexers>, jobs: Vec<Job>, limits: CollectLimits) {
    let s = Arc::clone(search);
    let ix = Arc::clone(indexers);
    let handle = tokio::spawn(async move {
        let one = |job: Job| {
            let (s, ix) = (&s, &ix);
            async move {
                match job.from_cache.clone() {
                    Some(m) => collect_cached(s, ix, job, &m, limits).await,
                    None => collect_one(s, ix, job, limits).await,
                }
            }
        };
        futures_util::future::join_all(jobs.into_iter().map(one)).await;
        s.finish();
    });
    *lock(&search.task) = Some(handle.abort_handle());
    if search.is_cancelled() {
        handle.abort();
    }
}

fn request_row(job: &Job, fitted: &Query) -> RequestAdd {
    RequestAdd {
        at: crate::now(),
        instance_id: None,
        indexer_id: job.ix.id,
        kind: fitted.kind().as_str(),
        source: "manual",
        query: Some(fitted.canonical()),
        title: None,
        origin: "error",
        error: None,
        ms: 0,
        releases: 0,
        filtered: 0,
        extras: 0,
    }
}

async fn collect_one(search: &Arc<Search>, indexers: &Arc<Indexers>, job: Job, lim: CollectLimits) {
    let started = Instant::now();
    search.update(job.idx, |p| {
        p.state = IndexerState::Running;
        p.started = Some(started);
    });
    let mut offset: u32 = 0;
    let mut pages: u32 = 0;
    let mut got: usize = 0;
    let mut error: Option<&'static str> = None;
    let mut more = false;
    loop {
        if search.is_cancelled() {
            break;
        }
        if started.elapsed() >= lim.indexer_time {
            error = Some("timeout");
            more = true;
            break;
        }
        let mut q = job.query.clone();
        q.limit = job.page_size;
        q.offset = offset;
        let asked = Instant::now();
        let answer = tokio::time::timeout(lim.page_time, indexers.search(&job.ix, &q)).await;
        let ms = stats::millis(asked.elapsed());
        let mut log = request_row(&job, &q);
        log.ms = ms;
        let (page, origin) = match answer {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => {
                error = Some(e.code());
                log.error = error;
                indexers.log_request(log);
                break;
            }
            Err(_) => {
                error = Some("timeout");
                log.error = error;
                indexers.log_request(log);
                break;
            }
        };
        log.origin = origin.as_str();
        log.releases = i64::try_from(page.releases.len()).unwrap_or(i64::MAX);
        indexers.log_request(log);

        let n = page.releases.len();
        let reported = page.total;
        let rows: Vec<Row> = page
            .releases
            .into_iter()
            .map(|r| {
                let link = indexers
                    .mint_manual_link(job.ix.id, &r.link, &r.title)
                    .map(|t| format!("/api/v1/search/download/{}/{t}", job.ix.id));
                to_row(job.idx, r, link)
            })
            .collect();
        let room = {
            let mut all = write(&search.rows);
            let room = lim.max_rows.saturating_sub(all.len());
            let take = rows.len().min(room);
            all.extend(rows.into_iter().take(take));
            take
        };
        pages += 1;
        got += room;
        offset = offset.saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
        // A total that is more than this page held is the indexer's own; equal, it may only be the
        // page's size (an answer without a total).
        let believable = usize::try_from(reported).is_ok_and(|t| t > n);
        search.update(job.idx, |p| {
            p.origin = Some(origin.as_str().to_owned());
            p.pages = pages;
            p.releases = got;
            if believable {
                p.reported_total = Some(reported);
            }
        });
        if room < n {
            more = true;
            break;
        }
        if n == 0 {
            break;
        }
        if job.browse {
            more = n as u64 >= u64::from(job.page_size);
            break;
        }
        if believable {
            if u64::from(offset) >= reported {
                break;
            }
        } else if (n as u64) < u64::from(job.page_size) {
            break;
        }
        if pages >= lim.pages || got >= lim.per_indexer {
            more = true;
            break;
        }
    }
    let ms = stats::millis(started.elapsed());
    search.update(job.idx, |p| {
        p.state = if error.is_some() { IndexerState::Failed } else { IndexerState::Done };
        p.error = error.map(str::to_owned);
        p.more = more;
        p.ms = ms;
    });
}

// ---- reading the cache instead -------------------------------------------------------------------

/// Cached answers read per batch of a cache-only search.
const CACHE_BATCH: i64 = 64;

/// The id kinds a cache-only search matches, as `Query::terms` names them, and the release
/// attributes that carry them.
const ID_ATTRS: [(&str, &[&str]); 3] = [("imdb", &["imdb", "imdbid"]), ("tvdb", &["tvdbid"]), ("tmdb", &["tmdbid"])];

/// An id as digits without `tt` and leading zeros, so `tt0133093`, `0133093` and `133093` agree.
fn id_digits(v: &str) -> Option<&str> {
    let v = v.trim();
    let v = v.strip_prefix("tt").or_else(|| v.strip_prefix("TT")).unwrap_or(v);
    let d = v.trim_start_matches('0');
    (!d.is_empty() && d.len() <= 12 && d.bytes().all(|b| b.is_ascii_digit())).then_some(d)
}

/// What a cache-only search keeps of the cached releases: the indexer matched the request it was
/// sent, so predatarr matches this one itself (docs/specs/indexer-proxy.md §8.7).
#[derive(Debug, Default, Clone)]
pub struct CacheMatch {
    /// Words the title must have (and not have); `None` = any title.
    pub text: Option<Text>,
    /// `(kind, digits)`, kind as in [`ID_ATTRS`].
    pub ids: Vec<(&'static str, String)>,
    /// Newznab categories; a main category (`2000`) takes its subcategories. Empty = any.
    pub categories: Vec<u32>,
    pub season: Option<u32>,
    /// Only with a season.
    pub ep: Option<u32>,
}

impl CacheMatch {
    /// From the validated request: `q` the text without its id tokens, ids as the query holds them.
    pub fn new(
        q: Option<&str>,
        ids: [Option<&str>; 3],
        categories: Vec<u32>,
        season: Option<u32>,
        ep: Option<u32>,
    ) -> CacheMatch {
        let text = q.map(Text::parse).filter(|t| !t.include.is_empty() || !t.exclude.is_empty());
        let ids = ID_ATTRS
            .iter()
            .zip(ids)
            .filter_map(|((kind, _), v)| v.and_then(id_digits).map(|d| (*kind, d.to_owned())))
            .collect();
        CacheMatch { text, ids, categories, season, ep: season.and(ep) }
    }

    /// The id this release's attributes give for `kind`, if any.
    fn attr_id<'a>(r: &'a Release, kind: &str) -> Option<&'a str> {
        let names = ID_ATTRS.iter().find(|(k, _)| *k == kind).map_or(&[][..], |(_, n)| *n);
        r.attrs.iter().find(|(k, _)| names.contains(&k.as_str())).and_then(|(_, v)| id_digits(v))
    }

    fn category_fits(&self, r: &Release) -> bool {
        self.categories.is_empty()
            || r.categories.iter().any(|c| {
                self.categories.iter().any(|w| w == c || (*w % 1000 == 0 && *c < 100_000 && c / 1000 * 1000 == *w))
            })
    }

    /// Whether a release of a cached answer belongs to this search; `terms` are those of the
    /// request the answer was for.
    pub fn accepts(&self, terms: &str, r: &Release) -> bool {
        if !self.category_fits(r) {
            return false;
        }
        let text_fits = || self.text.as_ref().is_none_or(|t| t.matches(&normalize(&r.title)));
        let found = if self.ids.is_empty() {
            text_fits()
        } else {
            // A release that names another id of a kind asked for is another title.
            if self.ids.iter().any(|(kind, id)| Self::attr_id(r, kind).is_some_and(|a| a != id)) {
                return false;
            }
            let by_attr = self.ids.iter().any(|(kind, id)| Self::attr_id(r, kind) == Some(id.as_str()));
            // The answer to a search by the same id: the indexer matched it.
            let by_request = terms
                .split_whitespace()
                .filter_map(|t| t.split_once(':'))
                .any(|(kind, v)| self.ids.iter().any(|(k, id)| *k == kind && id_digits(v) == Some(id.as_str())));
            by_attr || by_request || (self.text.is_some() && text_fits())
        };
        if !found {
            return false;
        }
        if let Some(season) = self.season {
            let parsed = relinfo::parse(&r.title);
            if parsed.season != Some(season) || self.ep.is_some_and(|e| parsed.episode != Some(e)) {
                return false;
            }
        }
        true
    }
}

/// A cache-only search of one indexer: its cached search and RSS answers, the last stored first,
/// matched with `m`. Nothing is sent to the indexer and nothing lands in the request log, since no
/// request was made.
async fn collect_cached(search: &Arc<Search>, indexers: &Arc<Indexers>, job: Job, m: &CacheMatch, lim: CollectLimits) {
    let started = Instant::now();
    search.update(job.idx, |p| {
        p.state = IndexerState::Running;
        p.started = Some(started);
        p.origin = Some("cache".to_owned());
    });
    let mut before = i64::MAX;
    let mut pages: u32 = 0;
    let mut got: usize = 0;
    let mut error: Option<&'static str> = None;
    let mut more = false;
    // The same release sits in many answers (each RSS poll, each search that found it): once.
    let mut seen: HashSet<String> = HashSet::new();
    loop {
        if search.is_cancelled() {
            break;
        }
        if started.elapsed() >= lim.indexer_time {
            error = Some("timeout");
            more = true;
            break;
        }
        let (answers, next) = match indexers.cached_answers(job.ix.id, before, CACHE_BATCH).await {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!(indexer = job.ix.id, error = %e, "reading the cache for a manual search failed");
                error = Some("internal_error");
                break;
            }
        };
        let mut rows = Vec::new();
        let mut full = false;
        for (terms, releases) in answers {
            pages = pages.saturating_add(1);
            for r in releases {
                if !m.accepts(&terms, &r) {
                    continue;
                }
                let key = if r.guid.is_empty() { format!("{}\n{}", r.title, r.size) } else { r.guid.clone() };
                if !seen.insert(key) {
                    continue;
                }
                if got + rows.len() >= lim.per_indexer {
                    full = true;
                    break;
                }
                let link = indexers
                    .mint_manual_link(job.ix.id, &r.link, &r.title)
                    .map(|t| format!("/api/v1/search/download/{}/{t}", job.ix.id));
                rows.push(to_row(job.idx, r, link));
            }
            if full {
                break;
            }
        }
        let n = rows.len();
        let room = {
            let mut all = write(&search.rows);
            let room = lim.max_rows.saturating_sub(all.len());
            let take = n.min(room);
            all.extend(rows.into_iter().take(take));
            take
        };
        got += room;
        search.update(job.idx, |p| {
            p.pages = pages;
            p.releases = got;
        });
        if full || room < n {
            more = true;
            break;
        }
        match next {
            Some(b) => before = b,
            None => break,
        }
    }
    let ms = stats::millis(started.elapsed());
    search.update(job.idx, |p| {
        p.state = if error.is_some() { IndexerState::Failed } else { IndexerState::Done };
        p.error = error.map(str::to_owned);
        p.more = more;
        p.ms = ms;
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn metas() -> Vec<IndexerMeta> {
        vec![IndexerMeta::new(10, "Alpha", "usenet"), IndexerMeta::new(20, "beta", "torrent")]
    }

    struct B(Row);

    fn b(title: &str) -> B {
        let parsed = ParsedRelease::default();
        B(Row {
            indexer: 0,
            title: title.to_owned(),
            norm: normalize(title),
            group_lc: None,
            size: 1000,
            published: Some(1_000),
            categories: vec![],
            category: None,
            seeders: None,
            peers: None,
            grabs: None,
            files: None,
            passworded: None,
            info_url: None,
            magnet_url: None,
            download_factor: None,
            upload_factor: None,
            min_ratio: None,
            min_seed_time: None,
            tags: vec![],
            freeleech: false,
            download: None,
            parsed,
            same: same_key(title),
        })
    }

    impl B {
        fn ix(mut self, i: usize) -> B {
            self.0.indexer = i;
            self
        }
        fn size(mut self, v: u64) -> B {
            self.0.size = v;
            self
        }
        fn at(mut self, v: Option<i64>) -> B {
            self.0.published = v;
            self
        }
        fn cat(mut self, v: &'static str) -> B {
            self.0.category = Some(v);
            self
        }
        fn res(mut self, v: u32) -> B {
            self.0.parsed.resolution = Some(v);
            self
        }
        fn src(mut self, v: &str) -> B {
            self.0.parsed.source = Some(v.to_owned());
            self
        }
        fn codec(mut self, v: &str) -> B {
            self.0.parsed.codec = Some(v.to_owned());
            self
        }
        fn audio(mut self, v: &str) -> B {
            self.0.parsed.audio = Some(v.to_owned());
            self
        }
        fn hdr(mut self, v: &str) -> B {
            self.0.parsed.hdr = Some(v.to_owned());
            self
        }
        fn group(mut self, v: &str) -> B {
            self.0.parsed.group = Some(v.to_owned());
            self.0.group_lc = Some(v.to_lowercase());
            self
        }
        fn year(mut self, v: i32) -> B {
            self.0.parsed.year = Some(v);
            self
        }
        fn lang(mut self, v: &str) -> B {
            self.0.parsed.languages.push(v.to_owned());
            self
        }
        fn seeders(mut self, v: i64) -> B {
            self.0.seeders = Some(v);
            self
        }
        fn peers(mut self, v: i64) -> B {
            self.0.peers = Some(v);
            self
        }
        fn grabs(mut self, v: i64) -> B {
            self.0.grabs = Some(v);
            self
        }
        fn files(mut self, v: i64) -> B {
            self.0.files = Some(v);
            self
        }
        fn pw(mut self, v: bool) -> B {
            self.0.passworded = Some(v);
            self
        }
        fn dl(mut self) -> B {
            self.0.download = Some("/dl".into());
            self
        }
    }

    fn rows(v: Vec<B>) -> Vec<Row> {
        v.into_iter().map(|b| b.0).collect()
    }

    fn q() -> ReleasesQuery {
        ReleasesQuery::default()
    }

    fn params(f: impl FnOnce(&mut ReleasesQuery)) -> Params {
        let mut query = q();
        f(&mut query);
        Params::from_query(&query, 1_000_000).unwrap()
    }

    /// The titles of a page, in order.
    fn titles(rows: &[Row], p: &Params) -> Vec<String> {
        run(rows, &metas(), p).page.into_iter().map(|i| rows[i as usize].title.clone()).collect()
    }

    fn s(v: &str) -> Option<String> {
        Some(v.to_owned())
    }

    // ---- text ----

    #[test]
    fn only_web_and_magnet_links_reach_the_browser() {
        let row = |comments: &str, magnet: &str| {
            let r = Release {
                title: "t".into(),
                comments: Some(comments.into()),
                attrs: vec![("magneturl".into(), magnet.into())],
                ..Release::default()
            };
            let row = to_row(0, r, None);
            (row.info_url, row.magnet_url)
        };
        let (web, magnet) = ("https://i.example/details/1", "magnet:?xt=urn:btih:abc");
        assert_eq!(row(web, magnet), (Some(web.to_owned()), Some(magnet.to_owned())));
        assert_eq!(row("vscode://file/x", "ms-msdt:/id"), (None, None));
        assert_eq!(row("javascript:alert(1)", "https://i.example/m"), (None, None));
    }

    #[test]
    fn text_has_words_phrases_and_exclusions() {
        let t = Text::parse(r#"  dune  "blu ray" -hdr -"web dl" -  "" "open"#);
        let words = |t: &[Term]| t.iter().map(|w| w.text.clone()).collect::<Vec<_>>();
        assert_eq!(words(&t.include), ["dune", "blu ray", "open"]);
        assert_eq!(words(&t.exclude), ["hdr", "web dl"]);
        assert_eq!(Text::parse("“blu ray” –hdr"), Text::parse("\"blu ray\" -hdr"), "as a phone types it");
        assert_eq!(Text::parse("").include.len(), 0);
        assert_eq!(Text::parse("   -- ").exclude.len(), 0);
    }

    #[test]
    fn titles_are_read_with_dots_dashes_and_underscores_as_spaces() {
        assert_eq!(normalize("Some.Movie_2020--1080p.BluRay.x264-GRP "), "some movie 2020 1080p bluray x264 grp");
        let r =
            rows(vec![b("Dune.Part.Two.2024.2160p.WEB-DL.DDP5.1-GRP"), b("Dune.1984.720p.BluRay"), b("Other.2160p")]);
        assert_eq!(titles(&r, &params(|q| q.q = s("dune 2160p"))), ["Dune.Part.Two.2024.2160p.WEB-DL.DDP5.1-GRP"]);
        assert_eq!(titles(&r, &params(|q| q.q = s("\"web dl\""))).len(), 1, "a phrase spans the dash");
        assert_eq!(titles(&r, &params(|q| q.q = s("DUNE -2160p"))), ["Dune.1984.720p.BluRay"]);
        assert_eq!(titles(&r, &params(|q| q.q = s("nothing"))).len(), 0);
        assert_eq!(titles(&r, &params(|q| q.q = s("-dune"))), ["Other.2160p"]);
    }

    #[test]
    fn every_word_must_be_somewhere_in_the_title_in_any_order() {
        let r =
            rows(vec![b("My.Test.of.the.Bread.2020"), b("Gingerbread_Contest-GRP"), b("Test.Only"), b("Bread.Only")]);
        let both = ["Gingerbread_Contest-GRP", "My.Test.of.the.Bread.2020"];
        for text in ["test bread", "bread test", "  BREAD   test "] {
            let mut found = titles(&r, &params(|q| q.q = s(text)));
            found.sort();
            assert_eq!(found, both, "{text}");
        }
        assert_eq!(titles(&r, &params(|q| q.q = s("\"test bread\""))).len(), 0, "a phrase stays exact");
        assert_eq!(titles(&r, &params(|q| q.q = s("test bread nothing"))).len(), 0);
    }

    #[test]
    fn words_are_found_however_the_title_spells_them() {
        let has = |text: &str, title: &str| Text::parse(text).matches(&normalize(title));
        for (text, title) in [
            ("webdl 2024", "Dune.2024.WEB-DL"),
            ("web-dl", "Dune.2024.WEBDL"),
            ("web-dl", "Dune.2024.WEBDLRip"),
            ("h264", "Dune.H.264-GRP"),
            ("spiderman", "Spider-Man.2002"),
            ("spider-man", "Spiderman.2002"),
            ("pokemon", "Pokémon.S01"),
            ("pokémon", "Pokemon.S01"),
            ("für", "Futter.fuer.alle"),
            ("für", "Futter.fur.alle"),
            ("fuer", "Futter.für.alle"),
            ("fur", "Futter.für.alle"),
            ("strasse", "Die Straße"),
            ("schindlers", "Schindler's List"),
            ("tom & jerry", "Tom.and.Jerry"),
            ("\"movie 2020\"", "Movie (2020) [1080p]"),
            ("hdr10+", "Dune.HDR10+.2160p"),
        ] {
            assert!(has(text, title), "{text} in {title}");
        }
        for (text, title) in [
            ("them", "The.Matrix"),
            ("2024", "Show.20.24"),
            ("hdr", "Dune.HD.R"),
            ("\"webdl\"", "Dune.WEB-DL"),
            ("hdr10+", "Dune.HDR10.2160p"),
            ("dune -webdl", "Dune.WEB-DL"),
            ("für", "Futter.for.alle"),
        ] {
            assert!(!has(text, title), "{text} not in {title}");
        }
    }

    // ---- merging copies ----

    #[test]
    fn copies_of_one_release_on_several_indexers_become_one_row() {
        let metas = vec![
            IndexerMeta::new(10, "Alpha", "usenet"),
            IndexerMeta::new(20, "Beta", "usenet"),
            IndexerMeta::new(30, "Gamma", "torrent"),
            IndexerMeta::new(40, "Delta", "usenet"),
        ];
        let r = rows(vec![
            b("Some.Movie.2020.1080p.WEB-GRP").ix(0).size(1_000_000),
            b("Some Movie 2020 1080p WEB GRP").ix(1).size(1_010_000),
            b("Some.Movie.2020.1080p.WEB-GRP").ix(2).size(1_000_000),
            b("Some.Movie.2020.1080p.WEB-GRP").ix(3).size(2_000_000),
            b("Some.Movie.2020.1080p.WEB-GRP").ix(0).size(1_000_000),
            b("Other.2020").ix(1),
        ]);
        let plain = run(&r, &metas, &params(|_| ()));
        assert_eq!(plain.matched, 6);
        assert!(plain.copies.is_empty(), "without merge nothing is folded");
        let out = run(&r, &metas, &params(|q| q.merge = Some(true)));
        // Row 1 joins row 0 (another indexer, the same words, 1 % apart). Row 2 is a torrent, row 3
        // twice the size, and row 4 the same indexer again: each another release.
        assert_eq!(out.matched, 5);
        assert_eq!(out.copies.get(&0), Some(&vec![1]));
        assert!(!out.page.contains(&1));
        assert_eq!(out.page.len(), 5);
        // A filter that drops the first copy leaves the other one alone in its place.
        let only_beta = run(
            &r,
            &metas,
            &params(|q| {
                q.merge = Some(true);
                q.indexer = s("20");
            }),
        );
        assert_eq!(only_beta.matched, 2);
        assert!(only_beta.copies.is_empty());
    }

    // ---- filters ----

    fn sample() -> Vec<Row> {
        rows(vec![
            b("A")
                .ix(0)
                .size(100)
                .at(Some(950_000))
                .cat("movies")
                .res(1080)
                .src("bluray")
                .codec("h265")
                .audio("dts")
                .hdr("hdr10")
                .group("RARBG")
                .lang("german")
                .dl()
                .pw(false),
            b("B")
                .ix(1)
                .size(5000)
                .at(Some(990_000))
                .cat("tv")
                .res(2160)
                .src("web-dl")
                .codec("h264")
                .audio("aac")
                .group("rarbg")
                .seeders(5)
                .peers(9)
                .grabs(3)
                .files(4)
                .pw(true),
            b("C").ix(0).size(300).at(None).cat("movies").res(720).src("bluray").lang("french").lang("multi").dl(),
            b("D").ix(1).size(700).at(Some(100)).seeders(0).grabs(50),
        ])
    }

    fn only(p: &Params) -> Vec<String> {
        let r = sample();
        let mut t = titles(&r, p);
        t.sort();
        t
    }

    #[test]
    fn every_filter_narrows_the_releases() {
        assert_eq!(only(&params(|q| q.indexer = s("20"))), ["B", "D"]);
        assert_eq!(only(&params(|q| q.indexer = s("10,20"))).len(), 4);
        assert_eq!(only(&params(|q| q.indexer = s("999"))).len(), 0, "an unknown value matches nothing");
        assert_eq!(only(&params(|q| q.indexer = s("abc"))).len(), 0);
        assert_eq!(only(&params(|q| q.protocol = s("torrent"))), ["B", "D"]);
        assert_eq!(only(&params(|q| q.resolution = s("1080,2160p"))), ["A", "B"]);
        assert_eq!(only(&params(|q| q.source = s("BluRay"))), ["A", "C"]);
        assert_eq!(only(&params(|q| q.codec = s("h264"))), ["B"]);
        assert_eq!(only(&params(|q| q.audio = s("dts,aac"))), ["A", "B"]);
        assert_eq!(only(&params(|q| q.hdr = s("hdr10"))), ["A"]);
        assert_eq!(only(&params(|q| q.group = s("RarBG"))), ["A", "B"], "groups match without case");
        assert_eq!(only(&params(|q| q.category = s("movies"))), ["A", "C"]);
        assert_eq!(only(&params(|q| q.language = s("multi,german"))), ["A", "C"]);
        assert_eq!(only(&params(|q| q.min_size = Some(300))), ["B", "C", "D"]);
        assert_eq!(only(&params(|q| q.max_size = Some(300))), ["A", "C"]);
        assert_eq!(
            only(&params(|q| q.max_age = Some(1))),
            ["A", "B"],
            "within a day of now; undated and old ones do not pass"
        );
        assert_eq!(only(&params(|q| q.min_seeders = Some(1))), ["B"], "no seeders at all does not pass");
        assert_eq!(only(&params(|q| q.min_seeders = Some(0))), ["B", "D"]);
        assert_eq!(only(&params(|q| q.min_grabs = Some(10))), ["D"]);
        assert_eq!(only(&params(|q| q.password = s("no"))), ["A", "C", "D"]);
        assert_eq!(only(&params(|q| q.password = s("yes"))), ["B"]);
        assert_eq!(only(&params(|q| q.password = s("any"))).len(), 4);
        assert_eq!(only(&params(|q| q.playable = Some(true))), ["A", "C"], "a Usenet release with a link");
        assert_eq!(only(&params(|q| q.playable = Some(false))).len(), 4);
        // Filters add up.
        assert_eq!(
            only(&params(|q| {
                q.category = s("movies");
                q.source = s("bluray");
                q.max_size = Some(150);
            })),
            ["A"]
        );
    }

    // ---- sorting ----

    #[test]
    fn every_column_sorts_both_ways_with_missing_values_last() {
        let r = sample();
        let order = |key: &str, dir: &str| {
            titles(
                &r,
                &params(|q| {
                    q.sort = s(key);
                    q.dir = s(dir);
                }),
            )
            .join("")
        };
        assert_eq!(order("published", "desc"), "BADC");
        assert_eq!(order("published", "asc"), "DABC");
        assert_eq!(order("title", "asc"), "ABCD");
        assert_eq!(order("title", "desc"), "DCBA");
        assert_eq!(order("indexer", "asc"), "ACBD", "Alpha before beta, ties by publication");
        assert_eq!(order("indexer", "desc"), "BDAC");
        assert_eq!(order("protocol", "asc"), "BDAC", "torrent before usenet");
        assert_eq!(order("protocol", "desc"), "ACBD");
        assert_eq!(order("size", "asc"), "ACDB");
        assert_eq!(order("size", "desc"), "BDCA");
        assert_eq!(order("grabs", "desc"), "DBAC");
        assert_eq!(order("grabs", "asc"), "BDAC");
        assert_eq!(order("seeders", "desc"), "BDAC");
        assert_eq!(order("seeders", "asc"), "DBAC");
        assert_eq!(order("peers", "desc"), "BADC");
        assert_eq!(order("peers", "asc"), "BADC", "one value, the others missing, ties by publication");
        assert_eq!(order("files", "asc"), "BADC");
        assert_eq!(order("resolution", "desc"), "BACD");
        assert_eq!(order("resolution", "asc"), "CABD");
        assert_eq!(order("source", "asc"), "ACBD");
        assert_eq!(order("source", "desc"), "BACD");
        assert_eq!(order("codec", "asc"), "BADC");
        assert_eq!(order("codec", "desc"), "ABDC");
        assert_eq!(order("audio", "asc"), "BADC");
        assert_eq!(order("group", "asc"), "BADC", "rarbg twice: the newer first");
        assert_eq!(order("category", "asc"), "ACBD");
        assert_eq!(order("category", "desc"), "BACD");
        assert_eq!(order("year", "asc"), "BADC");
        // The default is newest first; a text column starts A to Z, a number biggest first.
        assert_eq!(titles(&r, &params(|_| {})).join(""), "BADC");
        assert_eq!(titles(&r, &params(|q| q.sort = s("title"))).join(""), "ABCD");
        assert_eq!(titles(&r, &params(|q| q.sort = s("size"))).join(""), "BDCA");
    }

    #[test]
    fn year_sorts_numbers_and_ties_break_on_publication_then_title() {
        let r = rows(vec![
            b("x2").year(2020).at(Some(5)),
            b("x1").year(2020).at(Some(5)),
            b("y").year(2021).at(Some(9)),
            b("z").year(2020).at(Some(7)),
        ]);
        assert_eq!(titles(&r, &params(|q| q.sort = s("year"))).join(","), "y,z,x1,x2");
        assert_eq!(
            titles(
                &r,
                &params(|q| {
                    q.sort = s("year");
                    q.dir = s("asc");
                })
            )
            .join(","),
            "z,x1,x2,y"
        );
    }

    // ---- paging and facets ----

    #[test]
    fn pages_are_cut_from_the_sorted_matches() {
        let r = rows((0..10).map(|i| b(&format!("t{i}")).at(Some(i))).collect());
        let page = |o: usize, l: usize| {
            titles(
                &r,
                &params(|q| {
                    q.offset = Some(o);
                    q.limit = Some(l);
                }),
            )
            .join(",")
        };
        assert_eq!(page(0, 3), "t9,t8,t7");
        assert_eq!(page(8, 5), "t1,t0");
        assert_eq!(page(10, 5), "");
        assert_eq!(page(99, 5), "");
        let out = run(&r, &metas(), &params(|q| q.limit = Some(2)));
        assert_eq!((out.matched, out.page.len()), (10, 2));
    }

    fn counts(f: &[FacetValue]) -> Vec<(String, usize)> {
        f.iter().map(|v| (v.value.clone(), v.count)).collect()
    }

    #[test]
    fn a_facet_counts_over_every_filter_but_its_own() {
        let r = sample();
        let out = run(
            &r,
            &metas(),
            &params(|q| {
                q.category = s("movies");
                q.resolution = s("1080");
            }),
        );
        assert_eq!(out.matched, 1);
        // Resolution is counted with the category filter only: both movies, 1080 and 720.
        assert_eq!(counts(&out.facets.resolutions), [("1080".into(), 1), ("720".into(), 1)]);
        // Category is counted with the resolution filter only: A (movies) and B (tv) are 1080/2160...
        assert_eq!(counts(&out.facets.categories), [("movies".into(), 1)], "only a 1080 release: A");
        // Everything else is counted over both filters.
        assert_eq!(counts(&out.facets.indexers), [("10".into(), 1)]);
        assert_eq!(counts(&out.facets.sources), [("bluray".into(), 1)]);
        assert_eq!(out.facets.sources[0].label, "BluRay");
        assert_eq!(out.facets.resolutions[0].label, "1080p");
        assert_eq!(out.facets.codecs[0].label, "H.265");
        assert_eq!(out.facets.audios[0].label, "DTS");
        assert_eq!(out.facets.hdrs[0].label, "HDR10");
        assert_eq!(out.facets.categories[0].label, "Movies");
        assert_eq!(out.facets.protocols[0].label, "Usenet");
        assert_eq!(out.facets.languages[0].label, "German");
        assert_eq!(out.facets.indexers[0].label, "Alpha");
    }

    #[test]
    fn facets_are_ordered_by_count_then_label_and_groups_are_capped() {
        let mut v: Vec<B> = (0..40).map(|i| b(&format!("g{i}")).group(&format!("G{i:02}"))).collect();
        v.push(b("many1").group("TOP"));
        v.push(b("many2").group("top"));
        let r = rows(v);
        let out = run(&r, &metas(), &params(|_| {}));
        assert_eq!(out.facets.groups.len(), 30);
        assert_eq!((out.facets.groups[0].value.as_str(), out.facets.groups[0].count), ("top", 2));
        assert_eq!(out.facets.groups[0].label, "TOP", "the spelling first seen");
        assert_eq!(out.facets.groups[1].label, "G00", "equal counts by label");
        // The indexer facet lists the indexers that have releases, biggest first.
        let two = rows(vec![b("a").ix(1), b("b").ix(1), b("c").ix(0)]);
        let out = run(&two, &metas(), &params(|_| {}));
        assert_eq!(counts(&out.facets.indexers), [("20".into(), 2), ("10".into(), 1)]);
        assert_eq!(out.facets.indexers[0].label, "beta");
    }

    #[test]
    fn a_page_cut_from_a_partial_selection_equals_the_same_page_of_a_full_sort() {
        let v: Vec<B> = (0..300usize)
            .map(|i| {
                let mut r =
                    b(&format!("t{}", (i * 7919) % 101)).size(((i * 31) % 17) as u64).at(Some(((i * 13) % 23) as i64));
                if i % 3 != 0 {
                    r = r.seeders(((i * 5) % 11) as i64);
                }
                r
            })
            .collect();
        let r = rows(v);
        for key in ["title", "size", "seeders", "published"] {
            for dir in ["asc", "desc"] {
                let full = titles(
                    &r,
                    &params(|q| {
                        q.sort = s(key);
                        q.dir = s(dir);
                        q.limit = Some(500);
                    }),
                );
                assert_eq!(full.len(), 300);
                for (o, l) in [(0usize, 1usize), (0, 50), (37, 50), (120, 7), (250, 100), (299, 5), (300, 5)] {
                    let page = titles(
                        &r,
                        &params(|q| {
                            q.sort = s(key);
                            q.dir = s(dir);
                            q.offset = Some(o);
                            q.limit = Some(l);
                        }),
                    );
                    assert_eq!(page, full.iter().skip(o).take(l).cloned().collect::<Vec<_>>(), "{key} {dir} {o}+{l}");
                }
            }
        }
    }

    // ---- the query parameters ----

    #[test]
    fn bad_parameters_are_refused_with_a_message() {
        let bad = |f: &dyn Fn(&mut ReleasesQuery)| {
            let mut query = q();
            f(&mut query);
            Params::from_query(&query, 0).err()
        };
        assert!(bad(&|q| q.sort = s("colour")).is_some());
        assert!(bad(&|q| q.dir = s("up")).is_some());
        assert!(bad(&|q| q.password = s("maybe")).is_some());
        assert!(bad(&|q| q.limit = Some(0)).is_some());
        assert!(bad(&|q| q.limit = Some(501)).is_some());
        assert!(bad(&|q| q.q = Some("x".repeat(257))).is_some());
        assert!(bad(&|q| q.indexer = Some(vec!["1"; 201].join(","))).is_some());
        assert!(bad(&|q| q.limit = Some(500)).is_none());
        assert!(bad(&|q| q.indexer = Some(String::new())).is_none(), "an empty list is no filter");
    }

    #[test]
    fn rows_come_from_releases_with_their_attributes() {
        let rel = Release {
            title: "Some.Movie.2020.1080p".into(),
            guid: "g".into(),
            link: "l".into(),
            pub_date: Some("Mon, 19 Oct 2026 10:00:00 +0000".into()),
            size: 5,
            categories: vec![100_001, 5040],
            comments: Some("https://x/details".into()),
            attrs: vec![
                ("seeders".into(), "12".into()),
                ("grabs".into(), "-3".into()),
                ("files".into(), "7".into()),
                ("password".into(), "1".into()),
                ("magneturl".into(), "magnet:?xt=urn:btih:abc".into()),
            ],
        };
        let r = to_row(0, rel, Some("/dl".into()));
        assert_eq!((r.seeders, r.grabs, r.files, r.passworded), (Some(12), None, Some(7), Some(true)));
        assert_eq!(r.category, Some("tv"), "the first category that has a name");
        assert_eq!(r.published, Some(1_792_404_000));
        assert_eq!(r.info_url.as_deref(), Some("https://x/details"));
        assert_eq!(r.norm, "some movie 2020 1080p");
        let long = Release {
            title: "é".repeat(600),
            guid: String::new(),
            link: String::new(),
            pub_date: None,
            size: 0,
            categories: vec![],
            comments: None,
            attrs: vec![],
        };
        let t = to_row(0, long, None).title;
        assert!(t.len() <= MAX_TITLE && t.chars().all(|c| c == 'é'), "cut on a character boundary");
        assert_eq!(category_name(&[3030]), Some("audio"));
        assert_eq!(category_name(&[999_999]), None);
        assert_eq!(page_size(None), 100);
        assert_eq!(page_size(Some(10)), 50);
        assert_eq!(page_size(Some(100)), 100);
        assert_eq!(page_size(Some(9000)), 500);
    }

    /// `cargo test --release --lib -- search_store::tests::speed --ignored --nocapture`: 100 000 rows
    /// filtered, sorted and faceted (the spec's target is under 150 ms).
    #[test]
    #[ignore = "a measurement"]
    fn speed_of_a_hundred_thousand_rows() {
        let words = ["Dune", "Matrix", "Alien", "Heat", "Casino", "Brazil", "Fargo", "Ronin"];
        let sources = ["bluray", "web-dl", "webrip", "hdtv", "remux"];
        let codecs = ["h264", "h265", "av1", "xvid"];
        let groups = ["RARBG", "SPARKS", "NTb", "FGT", "YIFY", "TEPES", "CMRG"];
        let langs = ["german", "french", "multi", "vostfr"];
        let mut v = Vec::new();
        for i in 0..100_000usize {
            let title =
                format!("{}.{}.{}.1080p.{}.x264-{}", words[i % 8], 1990 + i % 35, i, sources[i % 5], groups[i % 7]);
            let mut r = b(&title)
                .ix(i % 2)
                .size((i as u64).wrapping_mul(7_919) % 90_000_000_000)
                .at(Some(1_700_000_000 + (i as i64 * 37) % 90_000_000))
                .cat(if i % 3 == 0 { "movies" } else { "tv" })
                .res([480, 720, 1080, 2160][i % 4])
                .src(sources[i % 5])
                .codec(codecs[i % 4])
                .audio("aac")
                .group(groups[i % 7])
                .seeders((i % 500) as i64)
                .grabs((i % 90) as i64);
            if i % 5 == 0 {
                r = r.lang(langs[i % 4]);
            }
            v.push(r);
        }
        let r = rows(v);
        for (what, p) in [
            ("no filter, newest first", params(|_| {})),
            (
                "text and two filters, by size",
                params(|q| {
                    q.q = s("dune 1080p -yify");
                    q.resolution = s("480,2160");
                    q.codec = s("h264,h265");
                    q.sort = s("size");
                }),
            ),
            (
                "by title, page 500",
                params(|q| {
                    q.sort = s("title");
                    q.offset = Some(500);
                    q.limit = Some(500);
                }),
            ),
            (
                "by group (text column), seeders filter",
                params(|q| {
                    q.sort = s("group");
                    q.min_seeders = Some(100);
                }),
            ),
        ] {
            let t = std::time::Instant::now();
            let out = run(&r, &metas(), &p);
            println!("{what}: {:?} ({} matched, {} on the page)", t.elapsed(), out.matched, out.page.len());
        }
    }

    // ---- the store ----

    fn one_meta() -> Vec<IndexerMeta> {
        vec![IndexerMeta::new(1, "x", "usenet")]
    }

    #[tokio::test]
    async fn the_store_holds_six_searches_and_drops_finished_ones_first() {
        let store = SearchStore::new();
        let first = store.create(one_meta(), &[false], false).unwrap();
        assert_eq!(first.id.len(), 32);
        assert!(crate::secrets::is_lower_hex(&first.id, 32));
        let mut ids = vec![first.id.clone()];
        for _ in 1..MAX_SEARCHES {
            ids.push(store.create(one_meta(), &[false], false).unwrap().id.clone());
        }
        // All six are running: no room.
        assert_eq!(store.create(one_meta(), &[false], false).err(), Some(CreateError::Busy));
        // A finished one makes room, the oldest finished first.
        store.get(&ids[2]).unwrap().finish();
        store.get(&ids[1]).unwrap().finish();
        let newest = store.create(one_meta(), &[false], false).unwrap();
        assert!(store.get(&newest.id).is_some());
        let gone: Vec<bool> = ids.iter().map(|i| store.get(i).is_none()).collect();
        assert_eq!(gone.iter().filter(|g| **g).count(), 1, "{gone:?}");
        // Cancelling frees a slot at once and marks the search.
        assert!(store.remove(&ids[0]));
        assert!(!store.remove(&ids[0]));
        assert_eq!(first.status().state, SearchState::Cancelled);
        assert!(store.get(&ids[0]).is_none());
    }

    #[tokio::test]
    async fn an_idle_search_expires_and_a_call_keeps_it_alive() {
        let store = SearchStore::new();
        store.configure(MAX_SEARCHES, Duration::from_millis(150), CollectLimits::default());
        let kept = store.create(one_meta(), &[false], false).unwrap();
        let lost = store.create(one_meta(), &[false], false).unwrap();
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert!(store.get(&kept.id).is_some(), "asking for it resets the idle time");
        }
        assert!(store.get(&lost.id).is_none(), "nobody asked for this one");
        assert_eq!(lost.status().state, SearchState::Cancelled);
    }

    #[tokio::test]
    async fn skipped_indexers_are_marked_and_a_fresh_status_shows_waiting_ones() {
        let store = SearchStore::new();
        let two = vec![IndexerMeta::new(1, "a", "usenet"), IndexerMeta::new(2, "b", "torrent")];
        let s = store.create(two, &[false, true], false).unwrap();
        let st = s.status();
        assert_eq!(st.state, SearchState::Running);
        assert_eq!((st.indexers[0].state, st.indexers[0].error.as_deref()), (IndexerState::Waiting, None));
        assert_eq!(
            (st.indexers[1].state, st.indexers[1].error.as_deref()),
            (IndexerState::Skipped, Some("not_supported"))
        );
        assert_eq!((st.total, st.finished), (0, None));
    }

    fn cached(title: &str, cats: &[u32], attrs: &[(&str, &str)]) -> Release {
        Release {
            title: title.to_owned(),
            categories: cats.to_vec(),
            attrs: attrs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            ..Release::default()
        }
    }

    #[test]
    fn the_cache_is_matched_by_words_category_id_and_episode() {
        let matrix = cached("The.Matrix.1999.1080p.BluRay-AAA", &[2040], &[("imdb", "0133093")]);
        let show = cached("Some.Show.S02E03.720p.WEB-BBB", &[5040, 100_123], &[]);
        let words = CacheMatch::new(Some("matrix -720p"), [None; 3], vec![], None, None);
        assert!(words.accepts("", &matrix) && !words.accepts("", &show));
        let browse = CacheMatch::new(Some("  "), [None; 3], vec![], None, None);
        assert!(browse.text.is_none() && browse.accepts("", &show));

        // A main category takes its subcategories; a subcategory only itself.
        assert!(CacheMatch::new(None, [None; 3], vec![2000], None, None).accepts("", &matrix));
        assert!(!CacheMatch::new(None, [None; 3], vec![2000], None, None).accepts("", &show));
        assert!(!CacheMatch::new(None, [None; 3], vec![2045], None, None).accepts("", &matrix));
        assert!(CacheMatch::new(None, [None; 3], vec![100_123], None, None).accepts("", &show));
        assert!(!CacheMatch::new(None, [None; 3], vec![100_000], None, None).accepts("", &show));

        // Ids: the release's own, or the request the answer was for; another id of the kind refuses.
        let by_id = CacheMatch::new(None, [Some("tt0133093"), None, None], vec![], None, None);
        assert!(by_id.accepts("", &matrix));
        assert!(!by_id.accepts("", &show));
        assert!(by_id.accepts("tmdb:603 imdb:133093", &show));
        let other = cached("The.Matrix.Reloaded.2003-CCC", &[2040], &[("imdbid", "tt0234215")]);
        assert!(!by_id.accepts("imdb:0133093", &other));
        let id_or_text = CacheMatch::new(Some("show"), [None, Some("81189"), None], vec![], None, None);
        assert!(id_or_text.accepts("", &show) && !id_or_text.accepts("", &matrix));

        let season = CacheMatch::new(None, [None; 3], vec![], Some(2), None);
        assert!(season.accepts("", &show) && !season.accepts("", &matrix));
        assert!(!CacheMatch::new(None, [None; 3], vec![], Some(2), Some(4)).accepts("", &show));
        assert_eq!(CacheMatch::new(None, [None; 3], vec![], None, Some(4)).ep, None, "an episode needs a season");
        assert_eq!((id_digits("TT00042"), id_digits("000"), id_digits("12a")), (Some("42"), None, None));
    }
}
