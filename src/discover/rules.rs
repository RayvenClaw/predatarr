//! Discovery rules: schema, validation and evaluation (anime-discovery spec
//! §4.3, §4.4). Evaluation is pure: no I/O, so previews are instant.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::model::{Candidate, Catalog, Format, NAME_MAX, Source};
use crate::arr::ArrKind;

pub const MAX_RULES: usize = 32;
const LIST_MAX: usize = 32;
const COUNTRIES_MAX: usize = 16;
const TAGS_MAX: usize = 8;
const RULE_NAME_MAX: usize = 64;
const ROOT_FOLDER_MAX: usize = 1024;

/// AniList's fixed genre vocabulary.
pub const GENRES: &[&str] = &[
    "Action",
    "Adventure",
    "Comedy",
    "Drama",
    "Ecchi",
    "Fantasy",
    "Hentai",
    "Horror",
    "Mahou Shoujo",
    "Mecha",
    "Music",
    "Mystery",
    "Psychological",
    "Romance",
    "Sci-Fi",
    "Slice of Life",
    "Sports",
    "Supernatural",
    "Thriller",
];

/// AniList `MediaSource` (version 3).
pub const SOURCES: &[&str] = &[
    "ORIGINAL",
    "MANGA",
    "LIGHT_NOVEL",
    "VISUAL_NOVEL",
    "VIDEO_GAME",
    "OTHER",
    "NOVEL",
    "DOUJINSHI",
    "ANIME",
    "WEB_NOVEL",
    "LIVE_ACTION",
    "GAME",
    "COMIC",
    "MULTIMEDIA_PROJECT",
    "PICTURE_BOOK",
];

/// TVmaze's genres, without `Anime` (AniList has those) and `Adult` (never added).
pub const SERIES_GENRES: &[&str] = &[
    "Action",
    "Adventure",
    "Children",
    "Comedy",
    "Crime",
    "DIY",
    "Drama",
    "Espionage",
    "Family",
    "Fantasy",
    "Food",
    "History",
    "Horror",
    "Legal",
    "Medical",
    "Music",
    "Mystery",
    "Nature",
    "Romance",
    "Science-Fiction",
    "Sports",
    "Supernatural",
    "Thriller",
    "Travel",
    "War",
    "Western",
];

/// TVmaze's show types.
pub const SERIES_TYPES: &[&str] = &[
    "Scripted",
    "Animation",
    "Reality",
    "Talk Show",
    "Documentary",
    "Game Show",
    "News",
    "Sports",
    "Variety",
    "Award Show",
    "Panel Show",
];

/// What `wikidata::GENRES` reduces film genres to.
pub const MOVIE_GENRES: &[&str] = &[
    "Action",
    "Adventure",
    "Animation",
    "Comedy",
    "Crime",
    "Documentary",
    "Drama",
    "Family",
    "Fantasy",
    "History",
    "Horror",
    "Music",
    "Mystery",
    "Romance",
    "Science Fiction",
    "Thriller",
    "War",
    "Western",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SequelMode {
    /// A sequel matches only if its franchise is in Sonarr (for a movie: or the
    /// film is in Radarr); taste filters are skipped.
    #[default]
    LibraryOnly,
    /// Sequels are filtered like new shows.
    Filter,
    /// Every sequel is filtered out.
    Skip,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Put matches on the Upcoming list for a human to approve.
    #[default]
    Propose,
    /// Add matches to Sonarr automatically (within the caps).
    Add,
}

/// Sonarr `MonitorTypes` a rule may use when adding a series.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum Monitor {
    #[default]
    Future,
    All,
    FirstSeason,
    LatestSeason,
    None,
}

impl Monitor {
    pub fn as_sonarr(self) -> &'static str {
        match self {
            Self::Future => "future",
            Self::All => "all",
            Self::FirstSeason => "firstSeason",
            Self::LatestSeason => "latestSeason",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct IncExc {
    pub include_any: Vec<String>,
    pub exclude_any: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TagFilter {
    pub include_any: Vec<String>,
    pub exclude_any: Vec<String>,
    /// Tags ranked below this (0–100) are ignored.
    pub min_rank: u8,
}

impl Default for TagFilter {
    fn default() -> Self {
        Self { include_any: Vec::new(), exclude_any: Vec::new(), min_rank: 60 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Match {
    /// 1–5 of TV, TV_SHORT, ONA, OVA, SPECIAL (Sonarr rules), or exactly MOVIE (Radarr rules).
    pub formats: Vec<Format>,
    /// ISO 3166-1 alpha-2 codes; empty = any country.
    pub countries: Vec<String>,
    /// Minimum AniList popularity (list entries) for new shows.
    pub min_popularity: u32,
    /// Minimum episode count; unknown counts pass.
    pub min_episodes: Option<u32>,
    pub genres: IncExc,
    pub tags: TagFilter,
    /// Source material (AniList `MediaSource`, e.g. `MANGA`); for series, TVmaze's show type.
    pub sources: IncExc,
    /// Original languages by name; empty = any, and an unknown one passes.
    pub languages: Vec<String>,
    /// Case-insensitive plain substrings matched against every title.
    pub title_exclude: Vec<String>,
    pub sequels: SequelMode,
}

impl Default for Match {
    fn default() -> Self {
        Self {
            formats: vec![Format::Tv, Format::Ona],
            countries: vec!["JP".into()],
            min_popularity: 0,
            min_episodes: None,
            genres: IncExc::default(),
            tags: TagFilter::default(),
            sources: IncExc::default(),
            languages: Vec::new(),
            title_exclude: Vec::new(),
            sequels: SequelMode::LibraryOnly,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SonarrDest {
    pub instance_id: i64,
    pub root_folder: String,
    pub quality_profile_id: i64,
    /// Sonarr tag labels (`^[a-z0-9-]{1,32}$`); missing ones are created on first add.
    #[serde(default = "default_tags")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub monitor: Monitor,
    #[serde(default = "yes")]
    pub season_folder: bool,
    /// Search for already-aired episodes right after adding.
    #[serde(default)]
    pub search_on_add: bool,
}

fn default_tags() -> Vec<String> {
    vec!["predatarr-discover".into()]
}

fn yes() -> bool {
    true
}

/// When Radarr considers an added movie available (Radarr `MovieStatusType`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum MinimumAvailability {
    Announced,
    InCinemas,
    #[default]
    Released,
}

impl MinimumAvailability {
    pub fn as_radarr(self) -> &'static str {
        match self {
            Self::Announced => "announced",
            Self::InCinemas => "inCinemas",
            Self::Released => "released",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RadarrDest {
    pub instance_id: i64,
    pub root_folder: String,
    pub quality_profile_id: i64,
    /// Radarr tag labels (`^[a-z0-9-]{1,32}$`); missing ones are created on first add.
    #[serde(default = "default_tags")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub minimum_availability: MinimumAvailability,
    /// Search for the movie right after adding.
    #[serde(default)]
    pub search_on_add: bool,
}

/// A stored rule's definition (everything but id and position). It points at
/// exactly one destination: `sonarr` for shows, or `radarr` for movies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleDef {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub catalog: Catalog,
    #[serde(default, rename = "match")]
    pub matcher: Match,
    #[serde(default)]
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sonarr: Option<SonarrDest>,
    /// Movies: `match.formats` must be exactly `["MOVIE"]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radarr: Option<RadarrDest>,
}

/// The instance a rule writes to, and the parts of its destination both kinds share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dest<'a> {
    pub kind: ArrKind,
    pub instance_id: i64,
    pub root_folder: &'a str,
    pub quality_profile_id: i64,
    pub tags: &'a [String],
}

impl RuleDef {
    /// The rule's destination. A validated rule has exactly one; a stored rule
    /// with neither reads as Sonarr instance 0, which is never found.
    pub fn dest(&self) -> Dest<'_> {
        match (&self.sonarr, &self.radarr) {
            (_, Some(r)) => Dest {
                kind: ArrKind::Radarr,
                instance_id: r.instance_id,
                root_folder: &r.root_folder,
                quality_profile_id: r.quality_profile_id,
                tags: &r.tags,
            },
            (Some(s), None) => Dest {
                kind: ArrKind::Sonarr,
                instance_id: s.instance_id,
                root_folder: &s.root_folder,
                quality_profile_id: s.quality_profile_id,
                tags: &s.tags,
            },
            (None, None) => {
                Dest { kind: ArrKind::Sonarr, instance_id: 0, root_folder: "", quality_profile_id: 0, tags: &[] }
            }
        }
    }

    pub fn instance_id(&self) -> i64 {
        self.dest().instance_id
    }

    pub fn is_movie(&self) -> bool {
        self.radarr.is_some()
    }
}

fn names_ok(list: &[String], max: usize) -> bool {
    list.len() <= max
        && list
            .iter()
            .all(|n| !n.trim().is_empty() && n.chars().count() <= NAME_MAX && !n.chars().any(char::is_control))
}

fn in_vocab(list: &[String], vocab: &[&str]) -> bool {
    list.iter().all(|n| vocab.iter().any(|v| v.eq_ignore_ascii_case(n)))
}

pub fn valid_tag_label(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl RuleDef {
    /// Shape and range checks. Sonarr ids are checked against the live
    /// instance separately (at save time and again before every write).
    pub fn validate(&self) -> Result<(), &'static str> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > RULE_NAME_MAX || name.chars().any(char::is_control) {
            return Err("name must be 1–64 characters without control characters.");
        }
        let m = &self.matcher;
        match (self.catalog, &self.sonarr, &self.radarr) {
            (Catalog::Series, Some(_), None) | (Catalog::Movies, None, Some(_)) => {}
            (Catalog::Series, ..) => return Err("A series rule goes to a Sonarr."),
            (Catalog::Movies, ..) => return Err("A movies rule goes to a Radarr."),
            (Catalog::Anime, Some(_), None) => {
                if m.formats.is_empty() || m.formats.len() > 5 || !m.formats.iter().all(|f| f.is_series()) {
                    return Err("match.formats must hold 1–5 of TV, TV_SHORT, ONA, OVA, SPECIAL for a Sonarr rule.");
                }
            }
            (Catalog::Anime, None, Some(_)) => {
                if m.formats != [Format::Movie] {
                    return Err("match.formats must be [\"MOVIE\"] for a Radarr rule.");
                }
            }
            _ => return Err("A rule needs exactly one destination: sonarr (shows) or radarr (movies)."),
        }
        if m.countries.len() > COUNTRIES_MAX
            || !m.countries.iter().all(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()))
        {
            return Err("match.countries must hold at most 16 upper-case ISO 3166-1 alpha-2 codes.");
        }
        if m.min_popularity > 10_000_000 {
            return Err("match.min_popularity must be 0 – 10 000 000.");
        }
        if m.min_episodes.is_some_and(|e| !(1..=10_000).contains(&e)) {
            return Err("match.min_episodes must be 1 – 10 000.");
        }
        let genres = match self.catalog {
            Catalog::Anime => GENRES,
            Catalog::Series => SERIES_GENRES,
            Catalog::Movies => MOVIE_GENRES,
        };
        for list in [&m.genres.include_any, &m.genres.exclude_any] {
            if !names_ok(list, LIST_MAX) || !in_vocab(list, genres) {
                return Err("match.genres must name genres of the rule's catalog (at most 32 each).");
            }
        }
        let sources: &[&str] = match self.catalog {
            Catalog::Anime => SOURCES,
            Catalog::Series => SERIES_TYPES,
            Catalog::Movies => &[],
        };
        for list in [&m.sources.include_any, &m.sources.exclude_any] {
            if !names_ok(list, LIST_MAX) || !in_vocab(list, sources) {
                return Err("match.sources must name source or show types of the rule's catalog (at most 32 each).");
            }
        }
        if !names_ok(&m.languages, LIST_MAX) {
            return Err("match.languages holds at most 32 names of 1–64 characters.");
        }
        if !names_ok(&m.tags.include_any, LIST_MAX) || !names_ok(&m.tags.exclude_any, LIST_MAX) {
            return Err("match.tags lists hold at most 32 names of 1–64 characters.");
        }
        if self.catalog != Catalog::Anime && !(m.tags.include_any.is_empty() && m.tags.exclude_any.is_empty()) {
            return Err("match.tags are for anime rules: no other source has them.");
        }
        if m.tags.min_rank > 100 {
            return Err("match.tags.min_rank must be 0 – 100.");
        }
        if !names_ok(&m.title_exclude, LIST_MAX) {
            return Err("match.title_exclude holds at most 32 entries of 1–64 characters.");
        }
        let s = self.dest();
        let movie = self.is_movie();
        if s.instance_id <= 0 || s.quality_profile_id <= 0 {
            return Err(if movie {
                "radarr.instance_id and radarr.quality_profile_id must be positive."
            } else {
                "sonarr.instance_id and sonarr.quality_profile_id must be positive."
            });
        }
        if s.root_folder.trim().is_empty()
            || s.root_folder.len() > ROOT_FOLDER_MAX
            || s.root_folder.chars().any(char::is_control)
        {
            return Err(if movie {
                "radarr.root_folder must be 1–1024 characters."
            } else {
                "sonarr.root_folder must be 1–1024 characters."
            });
        }
        if s.tags.len() > TAGS_MAX || !s.tags.iter().all(|t| valid_tag_label(t)) {
            return Err(if movie {
                "radarr.tags holds at most 8 labels of 1–32 characters a-z, 0-9 or '-'."
            } else {
                "sonarr.tags holds at most 8 labels of 1–32 characters a-z, 0-9 or '-'."
            });
        }
        Ok(())
    }
}

/// Why a rule didn't match: the first failing clause.
pub type Miss = &'static str;

fn has_any(have: &[String], want: &[String]) -> bool {
    want.iter().any(|w| have.iter().any(|h| h.eq_ignore_ascii_case(w)))
}

/// Evaluate `m` against `c`. `in_library`: the candidate's franchise maps to
/// a series that already exists in the rule's Sonarr instance.
pub fn evaluate(m: &Match, c: &Candidate, in_library: bool) -> Result<(), Miss> {
    if c.is_adult {
        return Err("adult");
    }
    if c.catalog == Catalog::Anime && !m.formats.contains(&c.format) {
        return Err("format");
    }
    // Kitsu and Jikan don't report a country; unknown passes (and such
    // candidates are never auto-added).
    if !m.countries.is_empty() && c.country.as_ref().is_some_and(|cc| !m.countries.contains(cc)) {
        return Err("country");
    }
    if !m.languages.is_empty() && c.language.as_ref().is_some_and(|l| !has_any(std::slice::from_ref(l), &m.languages)) {
        return Err("language");
    }
    if !m.title_exclude.is_empty() {
        let needles: Vec<String> = m.title_exclude.iter().map(|t| t.to_lowercase()).collect();
        if c.all_titles().any(|t| {
            let t = t.to_lowercase();
            needles.iter().any(|n| t.contains(n))
        }) {
            return Err("title_exclude");
        }
    }
    if c.is_sequel() {
        match m.sequels {
            SequelMode::Skip => return Err("sequel"),
            SequelMode::LibraryOnly if in_library => return Ok(()),
            SequelMode::LibraryOnly => return Err("sequel_not_in_library"),
            SequelMode::Filter => {}
        }
    }
    taste(m, c)
}

/// Genre, tag, source, popularity and episode filters.
fn taste(m: &Match, c: &Candidate) -> Result<(), Miss> {
    if !m.genres.include_any.is_empty() && !has_any(&c.genres, &m.genres.include_any) {
        return Err("genres");
    }
    if has_any(&c.genres, &m.genres.exclude_any) {
        return Err("genres");
    }
    let ranked: Vec<String> = c.tags.iter().filter(|t| t.rank >= m.tags.min_rank).map(|t| t.name.clone()).collect();
    if !m.tags.include_any.is_empty() && !has_any(&ranked, &m.tags.include_any) {
        return Err("tags");
    }
    if has_any(&ranked, &m.tags.exclude_any) {
        return Err("tags");
    }
    let origin: Vec<String> = c.origin.iter().cloned().collect();
    if !m.sources.include_any.is_empty() && c.origin.is_some() && !has_any(&origin, &m.sources.include_any) {
        return Err("sources");
    }
    if has_any(&origin, &m.sources.exclude_any) {
        return Err("sources");
    }
    // Fallback sources measure popularity differently; they skip this check.
    if !matches!(c.source, Source::Kitsu | Source::Jikan) && c.popularity < m.min_popularity {
        return Err("popularity");
    }
    if let (Some(min), Some(eps)) = (m.min_episodes, c.episodes)
        && eps < min
    {
        return Err("episodes");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::discover::model::{AiringStatus, PartialDate, TagRank};

    pub fn candidate(id: i64) -> Candidate {
        Candidate {
            anilist_id: id,
            catalog: Catalog::Anime,
            language: None,
            listed_tvdb: None,
            listed_season: None,
            listed_tmdb: None,
            mal_id: None,
            kitsu_id: None,
            source: Source::Anilist,
            title_romaji: Some(format!("Show {id}")),
            title_english: None,
            title_native: None,
            synonyms: vec![],
            format: Format::Tv,
            status: AiringStatus::NotYetReleased,
            country: Some("JP".into()),
            is_adult: false,
            origin: Some("MANGA".into()),
            genres: vec!["Action".into()],
            tags: vec![TagRank { name: "Isekai".into(), rank: 80, adult: false }],
            studios: vec![],
            start: PartialDate::new(Some(2027), Some(1), None).unwrap(),
            episodes: Some(12),
            popularity: 50_000,
            cover_url: None,
            site_url: None,
            prequels: vec![],
        }
    }

    type Case = (&'static str, Box<dyn Fn(&mut Candidate)>, bool, Result<(), Miss>);
    type Edit = Box<dyn FnOnce(&mut serde_json::Value)>;

    fn spec_match() -> Match {
        // The anime-discovery spec §4.3 example.
        serde_json::from_value(serde_json::json!({
            "formats": ["TV", "ONA"],
            "countries": ["JP"],
            "min_popularity": 5000,
            "genres": { "include_any": [], "exclude_any": ["Hentai", "Ecchi"] },
            "tags": { "exclude_any": ["Isekai"], "min_rank": 60 },
            "title_exclude": ["recap", "picture drama"],
            "sequels": "library_only"
        }))
        .unwrap()
    }

    #[test]
    fn spec_example_rule() {
        let m = spec_match();
        let mut c = candidate(1);
        c.tags[0].rank = 59; // below min_rank: ignored
        assert_eq!(evaluate(&m, &c, false), Ok(()));

        let cases: Vec<Case> = vec![
            ("adult", Box::new(|c| c.is_adult = true), true, Err("adult")),
            ("movie", Box::new(|c| c.format = Format::Movie), false, Err("format")),
            ("china", Box::new(|c| c.country = Some("CN".into())), false, Err("country")),
            ("unknown country", Box::new(|c| c.country = None), false, Ok(())),
            ("recap", Box::new(|c| c.synonyms = vec!["Show: The RECAP".into()]), false, Err("title_exclude")),
            ("ecchi", Box::new(|c| c.genres.push("ecchi".into())), false, Err("genres")),
            ("isekai", Box::new(|c| c.tags[0].rank = 60), false, Err("tags")),
            ("unpopular", Box::new(|c| c.popularity = 4999), false, Err("popularity")),
            ("sequel, not in library", Box::new(|c| c.prequels = vec![9]), false, Err("sequel_not_in_library")),
            // A library sequel skips the taste filters…
            (
                "unpopular isekai sequel in library",
                Box::new(|c| {
                    c.prequels = vec![9];
                    c.popularity = 300;
                }),
                true,
                Ok(()),
            ),
            // …but not format, country, adult or title_exclude.
            (
                "library sequel recap",
                Box::new(|c| {
                    c.prequels = vec![9];
                    c.title_english = Some("Recap special".into());
                }),
                true,
                Err("title_exclude"),
            ),
        ];
        for (name, edit, in_library, want) in cases {
            let mut c = candidate(1);
            c.tags[0].rank = 59;
            edit(&mut c);
            assert_eq!(evaluate(&m, &c, in_library), want, "{name}");
        }
    }

    #[test]
    fn sequel_modes_and_includes() {
        let mut m = Match::default();
        let mut c = candidate(2);
        c.prequels = vec![1];
        m.sequels = SequelMode::Skip;
        assert_eq!(evaluate(&m, &c, true), Err("sequel"));
        m.sequels = SequelMode::Filter;
        m.min_popularity = 60_000;
        assert_eq!(evaluate(&m, &c, true), Err("popularity"));
        m.min_popularity = 0;
        m.genres.include_any = vec!["Romance".into()];
        assert_eq!(evaluate(&m, &c, false), Err("genres"));
        m.genres.include_any = vec!["action".into()];
        m.sources.include_any = vec!["LIGHT_NOVEL".into()];
        assert_eq!(evaluate(&m, &c, false), Err("sources"));
        m.sources.include_any.clear();
        m.min_episodes = Some(13);
        assert_eq!(evaluate(&m, &c, false), Err("episodes"));
        c.episodes = None;
        assert_eq!(evaluate(&m, &c, false), Ok(()));
        // Fallback sources skip the popularity check.
        m.sequels = SequelMode::LibraryOnly;
        c.prequels.clear();
        m.min_popularity = 1_000_000;
        c.source = Source::Kitsu;
        assert_eq!(evaluate(&m, &c, false), Ok(()));
    }

    fn rule(edit: impl FnOnce(&mut serde_json::Value)) -> Result<(), &'static str> {
        let mut v = serde_json::json!({
            "name": "Seasonal TV",
            "match": { "formats": ["TV"] },
            "sonarr": { "instance_id": 1, "root_folder": "/tv/anime", "quality_profile_id": 4 }
        });
        edit(&mut v);
        let def: RuleDef = serde_json::from_value(v).map_err(|_| "parse")?;
        def.validate()
    }

    #[test]
    fn rule_validation() {
        assert_eq!(rule(|_| {}), Ok(()));
        let def: RuleDef = serde_json::from_value(serde_json::json!({
            "name": "x", "sonarr": { "instance_id": 1, "root_folder": "/a", "quality_profile_id": 1 }
        }))
        .unwrap();
        assert_eq!(def.action, Action::Propose);
        let sonarr = def.sonarr.as_ref().unwrap();
        assert_eq!(sonarr.monitor, Monitor::Future);
        assert_eq!(sonarr.tags, ["predatarr-discover"]);
        assert!(sonarr.season_folder && !sonarr.search_on_add && def.enabled);
        assert_eq!((def.dest().kind, def.instance_id(), def.is_movie()), (ArrKind::Sonarr, 1, false));
        // A stored Sonarr rule serializes as before: no `radarr` key.
        assert!(serde_json::to_value(&def).unwrap().get("radarr").is_none());

        let bad: Vec<Edit> = vec![
            Box::new(|v| v["name"] = "".into()),
            Box::new(|v| v["match"]["formats"] = serde_json::json!(["MOVIE"])),
            Box::new(|v| v["match"]["formats"] = serde_json::json!([])),
            Box::new(|v| v["match"]["countries"] = serde_json::json!(["jp"])),
            Box::new(|v| v["match"]["genres"] = serde_json::json!({ "exclude_any": ["Isekai"] })),
            Box::new(|v| v["match"]["sources"] = serde_json::json!({ "include_any": ["BOOK"] })),
            Box::new(|v| v["match"]["tags"] = serde_json::json!({ "min_rank": 101 })),
            Box::new(|v| v["match"]["title_exclude"] = serde_json::json!(["x".repeat(65)])),
            Box::new(|v| v["match"]["min_episodes"] = 0.into()),
            Box::new(|v| v["match"]["unknown"] = 1.into()),
            Box::new(|v| v["sonarr"]["instance_id"] = 0.into()),
            Box::new(|v| v["sonarr"]["root_folder"] = "".into()),
            Box::new(|v| v["sonarr"]["tags"] = serde_json::json!(["Has Space"])),
            Box::new(|v| v["sonarr"]["monitor"] = "pilot".into()),
            Box::new(|v| v["action"] = "delete".into()),
            Box::new(|v| v["match"]["formats"] = serde_json::json!(["TV", "MOVIE"])),
            // No destination, or both.
            Box::new(|v| {
                v.as_object_mut().unwrap().remove("sonarr");
            }),
            Box::new(|v| {
                v["radarr"] = serde_json::json!({ "instance_id": 2, "root_folder": "/m", "quality_profile_id": 1 })
            }),
        ];
        for (i, edit) in bad.into_iter().enumerate() {
            assert!(rule(edit).is_err(), "case {i}");
        }
    }

    fn movie_rule(edit: impl FnOnce(&mut serde_json::Value)) -> Result<RuleDef, &'static str> {
        let mut v = serde_json::json!({
            "name": "Anime films",
            "match": { "formats": ["MOVIE"] },
            "radarr": { "instance_id": 2, "root_folder": "/movies/anime", "quality_profile_id": 4 }
        });
        edit(&mut v);
        let def: RuleDef = serde_json::from_value(v).map_err(|_| "parse")?;
        def.validate().map(|()| def)
    }

    #[test]
    fn radarr_rules() {
        let def = movie_rule(|_| {}).unwrap();
        let r = def.radarr.as_ref().unwrap();
        assert_eq!((r.minimum_availability, r.search_on_add), (MinimumAvailability::Released, false));
        assert_eq!(r.tags, ["predatarr-discover"]);
        assert_eq!((def.dest().kind, def.instance_id(), def.is_movie()), (ArrKind::Radarr, 2, true));
        assert!(serde_json::to_value(&def).unwrap().get("sonarr").is_none());
        assert_eq!(
            movie_rule(|v| v["radarr"]["minimum_availability"] = "inCinemas".into())
                .unwrap()
                .radarr
                .unwrap()
                .minimum_availability,
            MinimumAvailability::InCinemas
        );

        let bad: Vec<Edit> = vec![
            Box::new(|v| v["match"]["formats"] = serde_json::json!(["TV"])),
            Box::new(|v| v["match"]["formats"] = serde_json::json!(["MOVIE", "ONA"])),
            Box::new(|v| v["radarr"]["instance_id"] = 0.into()),
            Box::new(|v| v["radarr"]["root_folder"] = "".into()),
            Box::new(|v| v["radarr"]["tags"] = serde_json::json!(["UPPER"])),
            Box::new(|v| v["radarr"]["minimum_availability"] = "tba".into()),
            Box::new(|v| v["radarr"]["monitor"] = "future".into()),
        ];
        for (i, edit) in bad.into_iter().enumerate() {
            assert!(movie_rule(edit).is_err(), "case {i}");
        }

        // A movie rule matches films only, and the sequel modes apply as for shows.
        let mut c = candidate(5);
        c.format = Format::Movie;
        assert_eq!(evaluate(&def.matcher, &c, false), Ok(()));
        c.prequels = vec![4];
        assert_eq!(evaluate(&def.matcher, &c, false), Err("sequel_not_in_library"));
        assert_eq!(evaluate(&def.matcher, &c, true), Ok(()));
        c.format = Format::Tv;
        assert_eq!(evaluate(&def.matcher, &c, true), Err("format"));
    }
}
