//! The query an *arr sends to the proxy: allowlisted, typed and bounded (spec §5.2), plus the
//! canonical form the cache key is built from (spec §7.1).
//!
//! Nothing here is forwarded as received: `upstream_pairs` rebuilds the upstream query from the
//! validated fields, so an unknown or malformed parameter never reaches an indexer.

use crate::hash::Sha256;

pub const DEFAULT_LIMIT: u32 = 100;
pub const MAX_LIMIT: u32 = 100;
pub const MAX_OFFSET: u32 = 10_000;
const MAX_CATS: usize = 32;
const MAX_Q: usize = 256;
/// The cache term of a request that names what it wants and has no id ([`Query::cache_terms`]).
pub const BY_NAME: &str = "by:name";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Caps,
    Search,
    TvSearch,
    Movie,
    /// Lidarr's search by artist and album.
    Music,
    /// Readarr's search by author and title.
    Book,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Caps => "caps",
            Self::Search => "search",
            Self::TvSearch => "tvsearch",
            Self::Movie => "movie",
            Self::Music => "music",
            Self::Book => "book",
        }
    }

    /// What an indexer's caps call the function.
    pub fn caps_name(self) -> &'static str {
        match self {
            Self::Movie => "movie-search",
            Self::TvSearch => "tv-search",
            Self::Music => "audio-search",
            Self::Book => "book-search",
            Self::Caps | Self::Search => "search",
        }
    }
}

/// How the cache treats a request (spec §7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Caps,
    /// A search with no text and no ids: the *arr's RSS poll (and its save/test search).
    Rss,
    Search,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Caps => "caps",
            Self::Rss => "rss",
            Self::Search => "search",
        }
    }
}

/// Why a request was refused, as the Newznab error code the *arr understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamError {
    /// 200: a required parameter is missing.
    Missing,
    /// 201: a parameter is not valid.
    Invalid,
    /// 202: no such function.
    NoSuchFunction,
}

impl ParamError {
    pub fn code(self) -> u16 {
        match self {
            Self::Missing => 200,
            Self::Invalid => 201,
            Self::NoSuchFunction => 202,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Missing => "Missing parameter",
            Self::Invalid => "Incorrect parameter",
            Self::NoSuchFunction => "No such function",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub mode: Mode,
    pub q: Option<String>,
    pub cat: Vec<u32>,
    pub limit: u32,
    pub offset: u32,
    pub extended: bool,
    pub season: Option<String>,
    pub ep: Option<String>,
    /// Digits only, without `tt`.
    pub imdbid: Option<String>,
    pub tmdbid: Option<String>,
    pub tvdbid: Option<String>,
    pub tvmazeid: Option<String>,
    pub rid: Option<String>,
    /// What a music search names, and what a book search does.
    pub artist: Option<String>,
    pub album: Option<String>,
    pub author: Option<String>,
    pub title: Option<String>,
    pub year: Option<String>,
    pub genre: Option<String>,
    pub maxage: Option<String>,
    /// `imdb:… tmdb:…` of the library item an expansion query was made for. Not part of the cache
    /// key; it only lets a hunt purge the entry (language-titles spec §7.3).
    pub owner: Option<String>,
}

fn digits(v: &str, max_len: usize) -> Result<String, ParamError> {
    if v.is_empty() || v.len() > max_len || !v.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ParamError::Invalid);
    }
    Ok(v.to_owned())
}

fn text(v: &str, max_len: usize) -> Result<Option<String>, ParamError> {
    let collapsed = v.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max_len || collapsed.chars().any(char::is_control) {
        return Err(ParamError::Invalid);
    }
    Ok(Some(collapsed).filter(|s| !s.is_empty()))
}

impl Query {
    /// Validate the raw `(name, value)` pairs. The first occurrence of a name wins; names outside
    /// the allowlist (including `apikey`) are ignored.
    pub fn parse(pairs: &[(String, String)]) -> Result<Self, ParamError> {
        let get = |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.trim());
        let mode = match get("t") {
            None | Some("") => return Err(ParamError::Missing),
            Some("caps") => Mode::Caps,
            Some("search") => Mode::Search,
            Some("tvsearch") => Mode::TvSearch,
            Some("movie") => Mode::Movie,
            Some("music") => Mode::Music,
            Some("book") => Mode::Book,
            Some(_) => return Err(ParamError::NoSuchFunction),
        };
        let mut cat = Vec::new();
        if let Some(raw) = get("cat").filter(|c| !c.is_empty()) {
            for part in raw.split(',') {
                if cat.len() >= MAX_CATS {
                    return Err(ParamError::Invalid);
                }
                cat.push(digits(part.trim(), 6)?.parse::<u32>().map_err(|_| ParamError::Invalid)?);
            }
            cat.sort_unstable();
            cat.dedup();
        }
        let limit = match get("limit").filter(|v| !v.is_empty()) {
            None => DEFAULT_LIMIT,
            Some(v) => digits(v, 6)?.parse::<u32>().map_err(|_| ParamError::Invalid)?.clamp(1, MAX_LIMIT),
        };
        let offset = match get("offset").filter(|v| !v.is_empty()) {
            None => 0,
            Some(v) => {
                let n = digits(v, 6)?.parse::<u32>().map_err(|_| ParamError::Invalid)?;
                if n > MAX_OFFSET {
                    return Err(ParamError::Invalid);
                }
                n
            }
        };
        let opt_digits = |name: &str, max: usize| -> Result<Option<String>, ParamError> {
            get(name).filter(|v| !v.is_empty()).map(|v| digits(v, max)).transpose()
        };
        let opt_text = |name: &str, max: usize| -> Result<Option<String>, ParamError> {
            Ok(get(name).map(|v| text(v, max)).transpose()?.flatten())
        };
        let imdbid = match get("imdbid").filter(|v| !v.is_empty()) {
            None => None,
            Some(v) => {
                let n = v.strip_prefix("tt").unwrap_or(v);
                Some(digits(n, 10)?)
            }
        };
        // Daily shows send `season=2024&ep=10/05`.
        let ep = match get("ep").filter(|v| !v.is_empty()) {
            None => None,
            Some(v) if v.len() <= 12 && v.bytes().all(|b| b.is_ascii_digit() || b == b'/' || b == b'-') => {
                Some(v.to_owned())
            }
            Some(_) => return Err(ParamError::Invalid),
        };
        Ok(Self {
            mode,
            q: opt_text("q", MAX_Q)?,
            cat,
            limit,
            offset,
            extended: get("extended") == Some("1"),
            season: opt_digits("season", 4)?,
            ep,
            imdbid,
            tmdbid: opt_digits("tmdbid", 12)?,
            tvdbid: opt_digits("tvdbid", 12)?,
            tvmazeid: opt_digits("tvmazeid", 12)?,
            rid: opt_digits("rid", 12)?,
            artist: opt_text("artist", MAX_Q)?,
            album: opt_text("album", MAX_Q)?,
            author: opt_text("author", MAX_Q)?,
            title: opt_text("title", MAX_Q)?,
            year: opt_digits("year", 4)?,
            genre: opt_text("genre", 64)?,
            maxage: opt_digits("maxage", 5)?,
            owner: None,
        })
    }

    pub fn kind(&self) -> Kind {
        if self.mode == Mode::Caps {
            return Kind::Caps;
        }
        let bare = self.q.is_none()
            && self.imdbid.is_none()
            && self.tmdbid.is_none()
            && self.tvdbid.is_none()
            && self.tvmazeid.is_none()
            && self.rid.is_none()
            && self.work().is_empty()
            && self.season.is_none()
            && self.ep.is_none()
            && self.year.is_none()
            && self.genre.is_none();
        if bare { Kind::Rss } else { Kind::Search }
    }

    /// The artist and album, or author and title, that the search names, by parameter.
    pub fn work(&self) -> Vec<(&'static str, &str)> {
        [("artist", &self.artist), ("author", &self.author), ("album", &self.album), ("title", &self.title)]
            .into_iter()
            .filter_map(|(k, v)| Some((k, v.as_deref()?)))
            .collect()
    }

    /// How releases name what a TV search asks for by number, for a text search in its place:
    /// `S01E02`, `S01`, or for a daily show (`season=2024&ep=10/05`) its date, `2024 10 05`. `None`
    /// without a season, or for numbers that say none of these.
    pub fn episode_text(&self) -> Option<String> {
        let number = |v: &str| v.parse::<u32>().ok();
        let s = number(self.season.as_deref()?)?;
        let Some(ep) = self.ep.as_deref() else { return Some(format!("S{s:02}")) };
        Some(match ep.split_once('/') {
            Some((month, day)) => format!("{s} {:02} {:02}", number(month)?, number(day)?),
            None => format!("S{s:02}E{:02}", number(ep)?),
        })
    }

    /// `imdb:… tmdb:…` tokens, for purging the cache by item (spec §7.5).
    pub fn terms(&self) -> String {
        let mut t = Vec::new();
        if let Some(o) = &self.owner {
            t.push(o.clone());
        }
        for (name, v) in
            [("imdb", &self.imdbid), ("tmdb", &self.tmdbid), ("tvdb", &self.tvdbid), ("tvmaze", &self.tvmazeid)]
        {
            if let Some(v) = v {
                t.push(format!("{name}:{v}"));
            }
        }
        t.join(" ")
    }

    /// [`Self::terms`] as the cache keeps them: a request without an id is marked as one by name.
    pub fn cache_terms(&self) -> String {
        let terms = self.terms();
        if terms.is_empty() && (self.q.is_some() || !self.work().is_empty()) { BY_NAME.to_owned() } else { terms }
    }

    /// The canonical request: the same for requests that mean the same thing (spec §7.1).
    pub fn canonical(&self) -> String {
        let mut s = format!("t={}", self.mode.as_str());
        let mut add = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                s.push('&');
                s.push_str(k);
                s.push('=');
                s.push_str(&v);
            }
        };
        add("q", self.q.as_ref().map(|q| q.to_lowercase()));
        add("cat", (!self.cat.is_empty()).then(|| self.cat.iter().map(u32::to_string).collect::<Vec<_>>().join(",")));
        add("limit", (self.limit != DEFAULT_LIMIT).then(|| self.limit.to_string()));
        add("offset", (self.offset != 0).then(|| self.offset.to_string()));
        add("extended", self.extended.then(|| "1".to_owned()));
        add("season", self.season.clone());
        add("ep", self.ep.clone());
        add("imdbid", self.imdbid.clone());
        add("tmdbid", self.tmdbid.clone());
        add("tvdbid", self.tvdbid.clone());
        add("tvmazeid", self.tvmazeid.clone());
        add("rid", self.rid.clone());
        for (k, v) in self.work() {
            add(k, Some(v.to_lowercase()));
        }
        add("year", self.year.clone());
        add("genre", self.genre.as_ref().map(|g| g.to_lowercase()));
        add("maxage", self.maxage.clone());
        s
    }

    /// The query a stored canonical request (spec §7.1) stands for, if it parses back to the same
    /// one. Used for RSS feeds, whose canonical form holds no free text.
    pub fn from_canonical(canonical: &str) -> Option<Self> {
        let pairs: Vec<(String, String)> = canonical
            .split('&')
            .map(|p| p.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
            .collect::<Option<_>>()?;
        let q = Self::parse(&pairs).ok()?;
        (q.canonical() == canonical).then_some(q)
    }

    /// The cache key: one indexer, one canonical request. The instance and the proxy key are not
    /// part of it, so instances share entries.
    pub fn cache_key(&self, indexer_id: i64) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(indexer_id.to_be_bytes());
        h.update(self.canonical().as_bytes());
        h.finalize()
    }

    /// Restrict `cat` to `allowed` (empty = no restriction). `None` when nothing is left, i.e.
    /// the *arr asked only for categories it was not given.
    pub fn restrict_categories(&mut self, allowed: &[u32]) -> Option<()> {
        if allowed.is_empty() {
            return Some(());
        }
        if self.cat.is_empty() {
            self.cat = allowed.to_vec();
            self.cat.sort_unstable();
            self.cat.dedup();
        } else {
            self.cat.retain(|c| allowed.contains(c));
        }
        (!self.cat.is_empty()).then_some(())
    }

    /// The query for the upstream indexer, without the API key.
    pub fn upstream_pairs(&self) -> Vec<(&'static str, String)> {
        let mut p = vec![("t", self.mode.as_str().to_owned())];
        if let Some(q) = &self.q {
            p.push(("q", q.clone()));
        }
        if !self.cat.is_empty() {
            p.push(("cat", self.cat.iter().map(u32::to_string).collect::<Vec<_>>().join(",")));
        }
        if self.mode != Mode::Caps {
            p.push(("limit", self.limit.to_string()));
            p.push(("offset", self.offset.to_string()));
            if self.extended {
                p.push(("extended", "1".to_owned()));
            }
        }
        for (k, v) in [("season", &self.season), ("ep", &self.ep)] {
            if let Some(v) = v {
                p.push((k, v.clone()));
            }
        }
        if let Some(i) = &self.imdbid {
            // Sonarr sends `tt…` and Radarr digits only, and both work against real indexers;
            // keep each mode's own form.
            p.push(("imdbid", if self.mode == Mode::TvSearch { format!("tt{i}") } else { i.clone() }));
        }
        for (k, v) in [
            ("tmdbid", &self.tmdbid),
            ("tvdbid", &self.tvdbid),
            ("tvmazeid", &self.tvmazeid),
            ("rid", &self.rid),
            ("artist", &self.artist),
            ("album", &self.album),
            ("author", &self.author),
            ("title", &self.title),
            ("year", &self.year),
            ("genre", &self.genre),
            ("maxage", &self.maxage),
        ] {
            if let Some(v) = v {
                p.push((k, v.clone()));
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_canonical_rss_request_parses_back_to_the_same_cache_key() {
        let pairs = |s: &str| -> Vec<(String, String)> {
            s.split('&').map(|p| p.split_once('=').unwrap()).map(|(k, v)| (k.into(), v.into())).collect()
        };
        for raw in [
            "t=movie&cat=2040,2000&extended=1&offset=0&limit=100",
            "t=tvsearch&cat=5000,5040,5070&extended=1&offset=0&limit=50",
            "t=search",
        ] {
            let q = Query::parse(&pairs(raw)).unwrap();
            let back = Query::from_canonical(&q.canonical()).unwrap();
            assert_eq!(back.cache_key(7), q.cache_key(7), "{raw}");
            assert_eq!(back.kind(), Kind::Rss);
        }
        for bad in ["", "t=movie&cat", "t=bogus", "t=movie&cat=2040,2000", "t=movie&limit=100"] {
            assert!(Query::from_canonical(bad).is_none(), "{bad}");
        }
    }

    fn pairs(q: &str) -> Vec<(String, String)> {
        url::form_urlencoded::parse(q.as_bytes()).into_owned().collect()
    }

    fn parse(q: &str) -> Result<Query, ParamError> {
        Query::parse(&pairs(q))
    }

    #[test]
    fn what_the_arr_really_sends() {
        // Recorded from Radarr 6.4.4 and Sonarr 4.0.20 (docs/specs/indexer-proxy.md §12.5).
        let radarr =
            parse("t=movie&cat=2000,2010&extended=1&apikey=K&offset=0&limit=100&tmdbid=603&imdbid=0133093").unwrap();
        assert_eq!(radarr.kind(), Kind::Search);
        assert_eq!(radarr.imdbid.as_deref(), Some("0133093"));
        assert_eq!(radarr.terms(), "imdb:0133093 tmdb:603");
        let sonarr = parse("t=tvsearch&cat=5030,5040&extended=1&apikey=K&offset=0&limit=100&tvdbid=81189&imdbid=tt0903747&season=1&ep=1").unwrap();
        assert_eq!(sonarr.imdbid.as_deref(), Some("0903747"));
        assert_eq!(sonarr.season.as_deref(), Some("1"));
        let rss = parse("t=movie&cat=2000&extended=1&apikey=K&offset=0&limit=100").unwrap();
        assert_eq!(rss.kind(), Kind::Rss);
        let text = parse("t=search&cat=2000&extended=1&offset=0&limit=100&q=Matrix%201999").unwrap();
        assert_eq!(text.kind(), Kind::Search);
    }

    #[test]
    fn tt_and_digits_share_a_cache_key_but_each_mode_forwards_its_own_form() {
        let a = parse("t=tvsearch&imdbid=tt0903747").unwrap();
        let b = parse("t=tvsearch&imdbid=0903747").unwrap();
        assert_eq!(a.cache_key(1), b.cache_key(1));
        assert!(a.upstream_pairs().contains(&("imdbid", "tt0903747".to_owned())));
        let m = parse("t=movie&imdbid=tt0133093").unwrap();
        assert!(m.upstream_pairs().contains(&("imdbid", "0133093".to_owned())));
    }

    #[test]
    fn the_key_ignores_noise_and_separates_what_matters() {
        let a = parse("t=search&q=Dune%202021&cat=2040,2000&apikey=A&junk=1").unwrap();
        let b = parse("t=search&cat=2000,2040,2000&q=dune%20%20%202021&apikey=B").unwrap();
        assert_eq!(a.cache_key(7), b.cache_key(7));
        assert_ne!(a.cache_key(7), a.cache_key(8));
        let c = parse("t=search&q=dune&offset=100").unwrap();
        let d = parse("t=search&q=dune").unwrap();
        assert_ne!(c.cache_key(7), d.cache_key(7));
        assert!(!a.canonical().contains("apikey") && !a.canonical().contains("junk"));
    }

    #[test]
    fn invalid_input_is_refused() {
        assert_eq!(parse(""), Err(ParamError::Missing));
        assert_eq!(parse("t=details"), Err(ParamError::NoSuchFunction));
        assert_eq!(parse("t=get"), Err(ParamError::NoSuchFunction));
        for bad in [
            "t=search&limit=abc",
            "t=search&offset=10001",
            "t=search&cat=2000,abc",
            "t=search&tvdbid=1;drop",
            "t=search&imdbid=tt12345678901",
            "t=search&season=12345",
            "t=search&ep=1%2C2",
            "t=search&q=a%00b",
        ] {
            assert_eq!(parse(bad), Err(ParamError::Invalid), "{bad}");
        }
        let long = format!("t=search&q={}", "a".repeat(257));
        assert_eq!(parse(&long), Err(ParamError::Invalid));
        let cats = (0..33).map(|i| (2000 + i).to_string()).collect::<Vec<_>>().join(",");
        assert_eq!(parse(&format!("t=search&cat={cats}")), Err(ParamError::Invalid));
    }

    #[test]
    fn limit_is_clamped_and_unknown_names_are_dropped() {
        assert_eq!(parse("t=search&limit=5000").unwrap().limit, 100);
        assert_eq!(parse("t=search&limit=0").unwrap().limit, 1);
        let q = parse("t=search&q=x&apikey=SECRET&o=../../etc&t=caps").unwrap();
        assert_eq!(q.mode, Mode::Search, "the first t wins");
        assert!(q.upstream_pairs().iter().all(|(k, v)| *k != "apikey" && !v.contains("SECRET")));
    }

    #[test]
    fn categories_are_restricted_to_the_link() {
        let mut q = parse("t=search&q=x&cat=2000,5000").unwrap();
        assert!(q.restrict_categories(&[2000, 2040]).is_some());
        assert_eq!(q.cat, vec![2000]);
        let mut q = parse("t=search&q=x&cat=5000").unwrap();
        assert!(q.restrict_categories(&[2000]).is_none());
        let mut q = parse("t=search&q=x").unwrap();
        assert!(q.restrict_categories(&[2040, 2000]).is_some());
        assert_eq!(q.cat, vec![2000, 2040]);
        let mut q = parse("t=search&q=x&cat=9999").unwrap();
        assert!(q.restrict_categories(&[]).is_some(), "an empty allow-list restricts nothing");
        assert_eq!(q.cat, vec![9999]);
    }

    #[test]
    fn daily_show_episode_forms() {
        let q = parse("t=tvsearch&season=2024&ep=10/05").unwrap();
        assert_eq!(q.ep.as_deref(), Some("10/05"));
    }

    #[test]
    fn an_episode_is_written_as_releases_name_it() {
        for (query, text) in [
            ("t=tvsearch&season=1&ep=2", Some("S01E02")),
            ("t=tvsearch&season=12&ep=103", Some("S12E103")),
            ("t=tvsearch&season=0&ep=4", Some("S00E04")),
            ("t=tvsearch&season=3", Some("S03")),
            ("t=tvsearch&season=2024&ep=10/05", Some("2024 10 05")),
            ("t=tvsearch&season=2024&ep=1/5", Some("2024 01 05")),
            ("t=tvsearch&ep=2", None),
            ("t=tvsearch&season=1&ep=2-3", None),
            ("t=tvsearch&season=1&ep=/", None),
            ("t=tvsearch&q=x", None),
        ] {
            assert_eq!(parse(query).unwrap().episode_text().as_deref(), text, "{query}");
        }
    }

    #[test]
    fn music_and_book_searches_name_a_work() {
        let feed = parse("t=music&cat=3000&extended=1&q=").unwrap();
        assert_eq!((feed.mode, feed.kind()), (Mode::Music, Kind::Rss));
        let album = parse("t=music&q=&artist=Ada%20Quill&album=Blue%20Hours&cat=3010,3040").unwrap();
        assert_eq!(album.kind(), Kind::Search);
        assert_eq!(album.canonical(), "t=music&cat=3010,3040&artist=ada quill&album=blue hours");
        let sent = album.upstream_pairs();
        assert!(
            sent.contains(&("artist", "Ada Quill".to_owned())) && sent.contains(&("album", "Blue Hours".to_owned()))
        );
        let book = parse("t=book&author=Ida%20Quill&title=The%20Long%20Way").unwrap();
        assert_eq!(book.work(), [("author", "Ida Quill"), ("title", "The Long Way")]);
        assert_ne!(book.cache_key(1), parse("t=book&author=Ida%20Quill&title=Another").unwrap().cache_key(1));
    }
}
