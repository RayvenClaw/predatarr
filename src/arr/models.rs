//! Serde models for the parts of the apps' APIs predatarr reads (Radarr's and Sonarr's v3; [`super::works`]
//! reads Lidarr's and the Readarr family's into these).
//!
//! Every field predatarr doesn't strictly need is optional or defaulted, so
//! a new *arr version adding or dropping fields doesn't break sync. Records
//! are validated after parsing (SPEC §8.2): ids > 0, strings ≤ 4 KiB,
//! language lists ≤ 64. A record that fails is skipped, not fatal.

use serde::{Deserialize, Serialize};

use super::ArrKind;
use crate::lang::{self, ExternalSub, Track};
use crate::rules::{FileEvidence, QualityInfo};

pub const MAX_STR: usize = 4096;
pub const MAX_LANGS: usize = 64;

fn ok_str(s: &str) -> bool {
    s.len() <= MAX_STR
}

fn ok_opt(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(ok_str)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatus {
    #[serde(default)]
    pub app_name: Option<String>,
    pub version: String,
}

impl SystemStatus {
    pub fn major(&self) -> Option<u64> {
        self.version.split('.').next()?.parse().ok()
    }
}

/// What the release filter keeps of one of the *arr's Torznab/Newznab entries: where it points and
/// its multi-language setting. The entry's API key is never read into it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ArrIndexer {
    /// The *arr's id of the entry, which release profiles name; 0 in a cache from before it was read.
    #[serde(default)]
    pub id: i64,
    pub base_url: String,
    pub multi_languages: Vec<i64>,
}

impl ArrIndexer {
    /// The Torznab/Newznab entries of a `GET /api/v3/indexer` answer; anything malformed is skipped.
    pub fn from_list(raw: &[serde_json::Value]) -> Vec<Self> {
        let field = |r: &serde_json::Value, name: &str| -> Option<serde_json::Value> {
            r.get("fields")?
                .as_array()?
                .iter()
                .find(|f| f.get("name").and_then(|n| n.as_str()) == Some(name))?
                .get("value")
                .cloned()
        };
        raw.iter()
            .filter(|r| matches!(r.get("implementation").and_then(|i| i.as_str()), Some("Torznab" | "Newznab")))
            .filter_map(|r| {
                let base_url = field(r, "baseUrl")?.as_str()?.to_owned();
                if base_url.len() > 2048 {
                    return None;
                }
                let multi_languages = match field(r, "multiLanguages") {
                    Some(serde_json::Value::Array(a)) if a.len() <= 128 => {
                        a.iter().map(|v| v.as_i64()).collect::<Option<_>>()?
                    }
                    None | Some(serde_json::Value::Null) => Vec::new(),
                    Some(_) => return None,
                };
                let id = r.get("id").and_then(|i| i.as_i64()).unwrap_or(0);
                Some(Self { id, base_url, multi_languages })
            })
            .collect()
    }
}

/// What the *arr refuses whatever the quality profile says: sizes and the words of its release
/// profiles (docs/specs/release-filter.md §4.4, §4.5). A part that could not be read is `None`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct ArrLimits {
    #[serde(default)]
    pub sizes: Option<Vec<SizeLimit>>,
    /// The largest release taken at all, in MB; 0: any (Settings → Indexers → Maximum Size).
    #[serde(default)]
    pub maximum_size: Option<i64>,
    /// The enabled release profiles.
    #[serde(default)]
    pub release_profiles: Option<Vec<ReleaseProfile>>,
}

/// The sizes the *arr takes for a quality (Settings → Quality), in MB per minute.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct SizeLimit {
    pub quality: String,
    /// None or 0: no limit.
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl SizeLimit {
    /// The sizes in a `GET /api/v3/qualitydefinition` answer; anything malformed is skipped.
    pub fn from_list(raw: &[serde_json::Value]) -> Vec<Self> {
        let limit = |r: &serde_json::Value, name: &str| match r.get(name) {
            None | Some(serde_json::Value::Null) => Some(None),
            Some(v) => v.as_f64().filter(|n| (0.0..=1e6).contains(n)).map(Some),
        };
        raw.iter()
            .take(256)
            .filter_map(|r| {
                let quality = r.get("quality")?.get("name")?.as_str().filter(|n| n.len() <= 64)?.to_owned();
                Some(Self { quality, min: limit(r, "minSize")?, max: limit(r, "maxSize")? })
            })
            .collect()
    }
}

/// An enabled release profile: a release must hold one of `required` and none of `ignored`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ReleaseProfile {
    pub id: i64,
    pub name: String,
    pub required: Vec<String>,
    pub ignored: Vec<String>,
    /// The *arr's indexer entry it is for; 0: all.
    pub indexer_id: i64,
    /// The items it is for: those with one of the tags; none: all.
    pub tags: Vec<i64>,
    /// It has a setting predatarr does not know, so what it refuses is not sure.
    pub unfamiliar: bool,
}

impl ReleaseProfile {
    /// The enabled profiles of a `GET /api/v3/releaseprofile` answer; anything malformed is skipped.
    pub fn from_list(raw: &[serde_json::Value]) -> Vec<Self> {
        use serde_json::Value;
        const KNOWN: [&str; 7] = ["id", "name", "enabled", "required", "ignored", "indexerId", "tags"];
        let unset = |v: &Value| match v {
            Value::Null | Value::Bool(false) => true,
            Value::Number(n) => n.as_f64() == Some(0.0),
            Value::String(s) => s.is_empty(),
            Value::Array(a) => a.is_empty(),
            Value::Bool(true) | Value::Object(_) => false,
        };
        let terms = |r: &Value, name: &str| match r.get(name) {
            None | Some(Value::Null) => Some(Vec::new()),
            Some(Value::Array(a)) if a.len() <= 1000 => a.iter().map(|t| t.as_str().map(str::to_owned)).collect(),
            Some(_) => None,
        };
        let tags = |r: &Value| match r.get("tags") {
            None | Some(Value::Null) => Some(Vec::new()),
            Some(Value::Array(a)) if a.len() <= 1024 => a.iter().map(Value::as_i64).collect(),
            Some(_) => None,
        };
        raw.iter()
            .take(500)
            .filter_map(Value::as_object)
            .filter(|o| o.get("enabled").and_then(Value::as_bool) == Some(true))
            .filter_map(|o| {
                let r = &Value::Object(o.clone());
                Some(Self {
                    id: o.get("id")?.as_i64()?,
                    name: o.get("name").and_then(Value::as_str).unwrap_or_default().chars().take(256).collect(),
                    required: terms(r, "required")?,
                    ignored: terms(r, "ignored")?,
                    indexer_id: match o.get("indexerId") {
                        None | Some(Value::Null) => 0,
                        Some(v) => v.as_i64()?,
                    },
                    tags: tags(r)?,
                    unfamiliar: o.iter().any(|(k, v)| !KNOWN.contains(&k.as_str()) && !unset(v)),
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LanguageRef {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityDef {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub resolution: i64,
}

/// The *arr's revision of a release or file within its quality: `version` 2 and up is a PROPER,
/// REPACK or v2, `real` counts a REAL on top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct Revision {
    #[serde(default = "Revision::first_version")]
    pub version: i64,
    #[serde(default)]
    pub real: i64,
}

impl Revision {
    fn first_version() -> i64 {
        1
    }

    fn is_first(&self) -> bool {
        self.version <= 1 && self.real <= 0
    }
}

impl Default for Revision {
    fn default() -> Self {
        Self { version: 1, real: 0 }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct QualityModel {
    #[serde(default)]
    pub quality: QualityDef,
    #[serde(default, skip_serializing_if = "Revision::is_first")]
    pub revision: Revision,
}

impl QualityModel {
    /// Above a first release of its quality: a PROPER, REPACK, v2 or REAL.
    pub fn revised(&self) -> bool {
        !self.revision.is_first()
    }
}

/// A field only the library browser shows: one of an unexpected type reads as absent, so an *arr
/// version that changes it cannot get the whole record skipped (the hunt needs the rest).
fn lenient<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

/// Like [`lenient`], for a list: anything but a list of `T` reads as empty.
fn lenient_list<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(lenient(d)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    #[serde(default)]
    pub audio_languages: Option<String>,
    #[serde(default)]
    pub subtitles: Option<String>,
    // What the library browser shows of a file (never evaluated).
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub video_codec: Option<String>,
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub video_dynamic_range_type: Option<String>,
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub video_bit_depth: Option<i64>,
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub audio_codec: Option<String>,
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub audio_channels: Option<f64>,
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub run_time: Option<String>,
}

/// The file part shared by Radarr movie files and Sonarr episode files.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFile {
    pub id: i64,
    #[serde(default)]
    pub relative_path: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub languages: Vec<LanguageRef>,
    #[serde(default)]
    pub quality: QualityModel,
    #[serde(default)]
    pub custom_format_score: Option<i64>,
    #[serde(default)]
    pub quality_cutoff_not_met: Option<bool>,
    #[serde(default)]
    pub media_info: Option<MediaInfo>,
    #[serde(default)]
    pub scene_name: Option<String>,
    /// Absolute path in the *arr's filesystem; parsed as a string, never opened.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub date_added: Option<String>,
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub release_group: Option<String>,
    // Radarr only.
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub edition: Option<String>,
    // Sonarr only.
    #[serde(default)]
    pub series_id: Option<i64>,
    #[serde(default)]
    pub season_number: Option<i64>,
}

impl MediaFile {
    pub fn valid(&self) -> bool {
        self.id > 0
            && ok_str(&self.relative_path)
            && ok_opt(&self.scene_name)
            && ok_opt(&self.path)
            && self.languages.len() <= MAX_LANGS
            && self.languages.iter().all(|l| ok_str(&l.name))
            && ok_str(&self.quality.quality.name)
            && self.media_info.as_ref().is_none_or(|m| ok_opt(&m.audio_languages) && ok_opt(&m.subtitles))
    }

    /// The directory holding the file, absolute and ending in the separator of the system the *arr
    /// runs on, as its folder listing wants it: `/tv/Show/Season 01/`, or on Windows
    /// `D:\TV\Show\Season 01\` and `\\nas\tv\Show\Season 01\`.
    pub fn directory(&self) -> Option<&str> {
        let path = self.path.as_deref()?;
        let drive = matches!(path.as_bytes(), [d, b':', b'\\', ..] if d.is_ascii_alphabetic());
        // On other systems a backslash is a character of the name.
        let separator = if path.starts_with('/') {
            '/'
        } else if drive || path.starts_with(r"\\") {
            '\\'
        } else {
            return None;
        };
        path.rfind(separator).and_then(|at| path.get(..=at))
    }

    /// File name without directory and extension: the stem subtitles share.
    pub fn video_stem(&self) -> Option<&str> {
        let name = self.relative_path.rsplit(['/', '\\']).next()?;
        name.rsplit_once('.').map(|(stem, _)| stem).filter(|s| !s.is_empty())
    }

    /// Evidence without external subtitles (those come from extrafile).
    pub fn evidence(&self) -> FileEvidence {
        let resolution = u32::try_from(self.quality.quality.resolution).unwrap_or(0);
        FileEvidence {
            file_id: self.id,
            relative_path: self.relative_path.clone(),
            release_name: self.scene_name.clone().filter(|s| !s.is_empty()),
            size: self.size.max(0),
            audio: self.media_info.as_ref().map(|m| lang::parse_track_list(m.audio_languages.as_deref().unwrap_or(""))),
            embedded_subs: self
                .media_info
                .as_ref()
                .map(|m| lang::parse_track_list(m.subtitles.as_deref().unwrap_or(""))),
            external_subs: None,
            release_langs: self
                .languages
                .iter()
                .map(|l| Track {
                    raw: l.name.chars().take(32).collect(),
                    lang: lang::Lang::parse(&l.name),
                    declared: false,
                })
                .collect(),
            quality: QualityInfo {
                name: self.quality.quality.name.clone(),
                resolution,
                source: self.quality.quality.source.clone(),
            },
            cf_score: self.custom_format_score.unwrap_or(0),
            cutoff_not_met: self.quality_cutoff_not_met.unwrap_or(false),
            scored: self.custom_format_score.is_some() && self.quality_cutoff_not_met.is_some(),
            external_fetched_at: None,
            revised: self.quality.revised(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    #[serde(default)]
    pub cover_type: String,
    #[serde(default)]
    pub url: Option<String>,
}

/// The local `/MediaCover/...` poster path, if it is one predatarr may proxy.
pub fn poster_path(images: &[Image]) -> Option<String> {
    cover(images, "poster").map(|(path, _)| path)
}

/// The local `/MediaCover/...` path of one cover type (`poster`, `fanart`, …), if it is one
/// predatarr may proxy, and its version, which changes whenever the image does (`0` when it is
/// missing): the time or, since Radarr 7, the hash the *arr appends (`?lastWrite=…`, `?h=…`).
///
/// An *arr with a URL base puts it in front (`/radarr/MediaCover/…`). It is left out here: the
/// instance's own address holds it already.
pub fn cover(images: &[Image], cover_type: &str) -> Option<(String, String)> {
    let url = images.iter().find(|i| i.cover_type == cover_type)?.url.as_deref()?;
    let (whole, query) = url.split_once('?').unwrap_or((url, ""));
    let path = whole.get(whole.rfind("/MediaCover/")?..)?;
    let safe = whole.starts_with('/')
        && !whole.starts_with("//")
        && path.len() <= 256
        && !path.contains("..")
        && path.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_'));
    let version = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("lastWrite=").or_else(|| kv.strip_prefix("h=")))
        .filter(|v| (1..=64).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("0");
    safe.then(|| (path.to_owned(), version.to_owned()))
}

/// Where the *arr serves a `/MediaCover/...` path to an API key: `/api/v3/mediacover/...`. The
/// `/MediaCover/` route itself belongs to the web UI and takes only its login, so with forms or
/// basic authentication it answers a key with a redirect to `/login`. The API route also falls
/// back to the original when a resized copy (`poster-500.jpg`) does not exist.
pub fn cover_api_path(path: &str) -> Option<String> {
    path.strip_prefix("/MediaCover/").map(|rest| format!("/api/v3/mediacover/{rest}"))
}

/// A rating as Radarr lists them per source (`imdb`, `tmdb`, …) and Sonarr as one.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Rating {
    #[serde(default, deserialize_with = "lenient")]
    pub value: Option<f64>,
    #[serde(default, deserialize_with = "lenient")]
    pub votes: Option<i64>,
}

/// Season numbers and counts as Sonarr reports them per series and season.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesStats {
    #[serde(default, deserialize_with = "lenient")]
    pub season_count: Option<i64>,
    #[serde(default, deserialize_with = "lenient")]
    pub episode_file_count: Option<i64>,
    /// Monitored episodes that aired (or have a file): what Sonarr's progress bar counts.
    #[serde(default, deserialize_with = "lenient")]
    pub episode_count: Option<i64>,
    #[serde(default, deserialize_with = "lenient")]
    pub total_episode_count: Option<i64>,
    #[serde(default, deserialize_with = "lenient")]
    pub size_on_disk: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Season {
    #[serde(default)]
    pub season_number: i64,
    #[serde(default)]
    pub monitored: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub statistics: Option<SeriesStats>,
}

/// The collection a movie belongs to.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Collection {
    #[serde(default, deserialize_with = "lenient")]
    pub title: Option<String>,
}

/// What the library browser shows of a movie or series beyond what the hunt reads. Every field is
/// lenient: none of them can get a record skipped.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TitleInfo {
    #[serde(default, deserialize_with = "lenient")]
    pub overview: Option<String>,
    /// Radarr: `tba`, `announced`, `inCinemas`, `released`, `deleted`; Sonarr: `continuing`,
    /// `ended`, `upcoming`, `deleted`.
    #[serde(default, deserialize_with = "lenient")]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "lenient_list")]
    pub genres: Vec<String>,
    /// Minutes.
    #[serde(default, deserialize_with = "lenient")]
    pub runtime: Option<i64>,
    #[serde(default, deserialize_with = "lenient")]
    pub certification: Option<String>,
    /// Absolute path in the *arr's filesystem; parsed as a string, never opened.
    #[serde(default, deserialize_with = "lenient")]
    pub path: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub title_slug: Option<String>,
    // Radarr.
    #[serde(default, deserialize_with = "lenient")]
    pub studio: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub in_cinemas: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub digital_release: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub physical_release: Option<String>,
    /// Whisparr has this one date alone.
    #[serde(default, deserialize_with = "lenient")]
    pub release_date: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub size_on_disk: Option<i64>,
    #[serde(default, deserialize_with = "lenient")]
    pub collection: Option<Collection>,
    #[serde(default, deserialize_with = "lenient")]
    pub youtube_trailer_id: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub website: Option<String>,
    // Sonarr.
    #[serde(default, deserialize_with = "lenient")]
    pub network: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub series_type: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub first_aired: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub last_aired: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub next_airing: Option<String>,
    #[serde(default, deserialize_with = "lenient_list")]
    pub seasons: Vec<Season>,
    #[serde(default, deserialize_with = "lenient")]
    pub statistics: Option<SeriesStats>,
    /// Radarr: per source (`imdb`, `tmdb`, `metacritic`, `rottenTomatoes`, `trakt`); Sonarr: one
    /// `{ value, votes }`. Kept raw and read by the library browser.
    #[serde(default)]
    pub ratings: serde_json::Value,
}

/// An alternate title of a movie or series, as Radarr and Sonarr list them.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlternateTitle {
    #[serde(default)]
    pub title: String,
    /// Sonarr: the season the title stands for; absent or -1 for the whole series.
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub season_number: Option<i64>,
    /// Sonarr: the season releases under this title number themselves as; absent or -1 for any.
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub scene_season_number: Option<i64>,
    /// Sonarr: whose numbering the title's releases follow (`tvdb`, `unknown:tvdb`); else the scene's.
    #[serde(default, deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub scene_origin: Option<String>,
}

impl AlternateTitle {
    /// Whether the title names one season of its series, not the series.
    pub fn season_bound(&self) -> bool {
        [self.season_number, self.scene_season_number].iter().any(|n| n.is_some_and(|n| n >= 0))
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Movie {
    pub id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub sort_title: Option<String>,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub monitored: bool,
    #[serde(default)]
    pub is_available: bool,
    #[serde(default)]
    pub movie_file: Option<MediaFile>,
    #[serde(default)]
    pub quality_profile_id: i64,
    #[serde(default)]
    pub tags: Vec<i64>,
    #[serde(default)]
    pub original_language: Option<LanguageRef>,
    #[serde(default)]
    pub added: Option<String>,
    #[serde(default)]
    pub images: Vec<Image>,
    #[serde(default)]
    pub tmdb_id: Option<i64>,
    #[serde(default)]
    pub imdb_id: Option<String>,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(default)]
    pub alternate_titles: Vec<AlternateTitle>,
    #[serde(default, deserialize_with = "lenient")]
    pub has_file: Option<bool>,
    #[serde(flatten)]
    pub info: TitleInfo,
}

impl Movie {
    pub fn valid(&self) -> bool {
        self.id > 0
            && ok_str(&self.title)
            && ok_opt(&self.sort_title)
            && self.tags.len() <= 1024
            && self.alternate_titles.len() <= 512
            && self.movie_file.as_ref().is_none_or(MediaFile::valid)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    pub id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub sort_title: Option<String>,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub monitored: bool,
    #[serde(default)]
    pub quality_profile_id: i64,
    #[serde(default)]
    pub tags: Vec<i64>,
    #[serde(default)]
    pub original_language: Option<LanguageRef>,
    #[serde(default)]
    pub added: Option<String>,
    #[serde(default)]
    pub images: Vec<Image>,
    #[serde(default)]
    pub tvdb_id: Option<i64>,
    #[serde(default)]
    pub tmdb_id: Option<i64>,
    #[serde(default)]
    pub imdb_id: Option<String>,
    #[serde(default)]
    pub alternate_titles: Vec<AlternateTitle>,
    /// Releases number the episodes in their own way, which Sonarr maps to its own.
    #[serde(default, deserialize_with = "lenient")]
    pub use_scene_numbering: Option<bool>,
    /// Chaptarr: the quality profile of its ebooks and of its audiobooks.
    #[serde(skip)]
    pub format_profiles: std::collections::HashMap<String, i64>,
    #[serde(flatten)]
    pub info: TitleInfo,
}

impl Series {
    /// Whether a release's season and episode numbers may mean others of Sonarr's.
    pub fn renumbered(&self) -> bool {
        self.use_scene_numbering != Some(false) || self.alternate_titles.iter().any(AlternateTitle::season_bound)
    }

    pub fn valid(&self) -> bool {
        self.id > 0
            && ok_str(&self.title)
            && ok_opt(&self.sort_title)
            && self.tags.len() <= 1024
            && self.alternate_titles.len() <= 512
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    pub id: i64,
    #[serde(default)]
    pub series_id: i64,
    #[serde(default)]
    pub season_number: i64,
    #[serde(default)]
    pub episode_number: i64,
    /// The episode's number across the whole series, which anime searches and releases use.
    #[serde(default)]
    pub absolute_episode_number: Option<i64>,
    /// The season and episode the scene gives it, where that differs from TVDB for the series.
    #[serde(default, deserialize_with = "lenient")]
    pub scene_season_number: Option<i64>,
    #[serde(default, deserialize_with = "lenient")]
    pub scene_episode_number: Option<i64>,
    #[serde(default)]
    pub title: Option<String>,
    /// Whisparr has a day here, and names it otherwise.
    #[serde(default, alias = "releaseDate")]
    pub air_date_utc: Option<String>,
    /// Its own quality profile, where it is not that of its title (Chaptarr).
    #[serde(skip)]
    pub quality_profile_id: Option<i64>,
    /// Minutes; 0 when not known, then Sonarr counts the series' runtime.
    #[serde(default, deserialize_with = "lenient")]
    pub runtime: Option<i64>,
    #[serde(default)]
    pub monitored: bool,
    #[serde(default)]
    pub has_file: bool,
    #[serde(default)]
    pub episode_file_id: i64,
}

impl Episode {
    /// Every season and episode Sonarr may search this episode by, in a series with these alternate
    /// titles; empty when that is its own number alone. This follows Sonarr's `GetSceneEpisodeMappings`
    /// (docs/specs/release-filter.md §13 P18). Sonarr leaves out the first number when an alternate
    /// title of the series' own name replaces it, which its API does not tell for sure: it stays here.
    pub fn search_numbers(&self, alternates: &[AlternateTitle]) -> Vec<(i64, i64)> {
        let own = (self.season_number, self.episode_number);
        let scene = (self.scene_season_number.unwrap_or(own.0), self.scene_episode_number.unwrap_or(own.1));
        let mut out = vec![scene];
        for a in alternates {
            let tvdb = matches!(a.scene_origin.as_deref(), Some("tvdb" | "unknown:tvdb"));
            let (season, episode) = if tvdb { own } else { scene };
            let named = a.season_number.filter(|n| *n >= 0);
            let asked = match a.scene_season_number.filter(|n| *n >= 0) {
                Some(release) if named.unwrap_or(release) == season => (release, episode),
                None if named.is_none_or(|n| n == own.0) => (season, episode),
                _ => continue,
            };
            if !out.contains(&asked) {
                out.push(asked);
            }
        }
        if out == [own] { Vec::new() } else { out }
    }

    pub fn valid(&self) -> bool {
        self.id > 0
            && self.series_id > 0
            && self.season_number >= 0
            && ok_opt(&self.title)
            && ok_opt(&self.air_date_utc)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraFile {
    #[serde(default)]
    pub relative_path: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub language_tags: Vec<String>,
    #[serde(default)]
    pub movie_file_id: Option<i64>,
    #[serde(default)]
    pub episode_file_id: Option<i64>,
}

impl ExtraFile {
    pub fn valid(&self) -> bool {
        ok_str(&self.relative_path)
            && self.language_tags.len() <= MAX_LANGS
            && self.language_tags.iter().all(|t| t.len() <= 64)
    }

    /// The parsed subtitle, if this is one. The path is only parsed, never opened.
    pub fn subtitle(&self, video_stem: Option<&str>) -> Option<ExternalSub> {
        if self.kind != "subtitle" || !self.valid() {
            return None;
        }
        lang::parse_subtitle_filename(&self.relative_path, video_stem, &self.language_tags)
    }
}

/// One entry of `/api/v3/filesystem`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FsEntry {
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub name: String,
}

/// A folder listing. Sonarr has no extra-file API, so external subtitles are
/// found by listing the episode's folder (names are parsed, files never opened).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct FsListing {
    #[serde(default)]
    pub files: Vec<FsEntry>,
}

impl FsListing {
    /// Subtitle file names, at most 10 000, each at most 4 KiB.
    pub fn subtitle_names(&self) -> Vec<String> {
        self.files
            .iter()
            .filter(|f| f.kind == "file" && f.name.len() <= MAX_STR)
            .filter(|f| {
                f.name
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| lang::SUBTITLE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
            })
            .take(10_000)
            .map(|f| f.name.clone())
            .collect()
    }
}

/// External subtitles among `names` that belong to the video file `stem`.
pub fn subtitles_for(names: &[String], stem: &str) -> Vec<ExternalSub> {
    names
        .iter()
        .filter(|n| n.len() > stem.len() && n.starts_with(stem) && n.as_bytes()[stem.len()] == b'.')
        .filter_map(|n| lang::parse_subtitle_filename(n, Some(stem), &[]))
        .take(64)
        .collect()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileItem {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub quality: Option<QualityDef>,
    #[serde(default)]
    pub items: Vec<ProfileItem>,
    #[serde(default)]
    pub allowed: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatItem {
    pub format: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub score: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityProfile {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub upgrade_allowed: bool,
    #[serde(default)]
    pub cutoff: i64,
    #[serde(default)]
    pub items: Vec<ProfileItem>,
    #[serde(default)]
    pub cutoff_format_score: i64,
    /// Lowest custom-format score a release may have to be accepted at all.
    #[serde(default)]
    pub min_format_score: i64,
    /// How much higher a release's score must be than the file's for the *arr to upgrade.
    #[serde(default)]
    pub min_upgrade_format_score: i64,
    #[serde(default)]
    pub format_items: Vec<FormatItem>,
    /// Radarr only: the language a release must have (`-1` Any, `-2` Original). Sonarr has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<LanguageRef>,
}

/// Radarr's profile language that accepts every release.
pub const LANGUAGE_ANY: i64 = -1;
/// Radarr's profile language that wants the movie's original language.
pub const LANGUAGE_ORIGINAL: i64 = -2;

/// What `GET /api/v3/moviefile` adds to a movie's file: the *arr computes the custom-format
/// score there, while the movie listing leaves it out.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileScore {
    pub id: i64,
    #[serde(default)]
    pub custom_format_score: Option<i64>,
    #[serde(default)]
    pub quality_cutoff_not_met: Option<bool>,
}

impl QualityProfile {
    /// Vertical resolution of the cutoff quality (or the best quality in a cutoff group).
    pub fn cutoff_resolution(&self) -> Option<u32> {
        fn find(items: &[ProfileItem], cutoff: i64) -> Option<u32> {
            for item in items {
                let quality_hit = item.quality.as_ref().is_some_and(|q| q.id == cutoff);
                let group_hit = item.quality.is_none() && item.id == Some(cutoff);
                if quality_hit || group_hit {
                    let res = item
                        .quality
                        .iter()
                        .map(|q| q.resolution)
                        .chain(item.items.iter().filter_map(|i| i.quality.as_ref()).map(|q| q.resolution))
                        .max()?;
                    return u32::try_from(res).ok();
                }
                if let Some(r) = find(&item.items, cutoff) {
                    return Some(r);
                }
            }
            None
        }
        find(&self.items, self.cutoff)
    }
}

impl QualityProfile {
    /// Rank of a quality in the profile (0 = lowest) and whether the profile allows it. All
    /// members of a group share one rank, as in the *arr: it tells them apart by custom-format
    /// score only. `None` if the profile doesn't list the quality.
    pub fn place(&self, name: &str) -> Option<(usize, bool)> {
        fn walk(items: &[ProfileItem], name: &str, pos: &mut usize, parent_allowed: bool) -> Option<(usize, bool)> {
            for item in items {
                let allowed = parent_allowed && item.allowed;
                match &item.quality {
                    Some(q) if q.name.eq_ignore_ascii_case(name) => return Some((*pos, allowed)),
                    Some(_) => *pos += 1,
                    None => {
                        let rank = *pos;
                        if let Some((_, allowed)) = walk(&item.items, name, &mut 0, allowed) {
                            return Some((rank, allowed));
                        }
                        *pos += 1;
                    }
                }
            }
            None
        }
        walk(&self.items, name, &mut 0, true)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SpecField {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Specification {
    /// The *arr's name of the condition (shown in the release filter's diagnostics).
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub implementation: String,
    #[serde(default)]
    pub negate: bool,
    /// Must match for its format to match (within the specifications of one implementation).
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub fields: Vec<SpecField>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CustomFormat {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub specifications: Vec<Specification>,
}

impl CustomFormat {
    /// *arr language ids this format positively matches (non-negated Language specs).
    pub fn language_ids(&self) -> Vec<i64> {
        self.specifications
            .iter()
            .filter(|s| s.implementation == "LanguageSpecification" && !s.negate)
            .filter(|s| {
                !s.fields.iter().any(|f| f.name == "exceptLanguage" && f.value == serde_json::Value::Bool(true))
            })
            .filter_map(|s| s.fields.iter().find(|f| f.name == "value")?.value.as_i64())
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Tag {
    pub id: i64,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaManagement {
    #[serde(default)]
    pub import_extra_files: bool,
    #[serde(default)]
    pub extra_file_extensions: String,
    /// "Analyse video files": off, the *arr reads no mediaInfo (no audio or subtitle languages).
    /// `None` when the answer does not say.
    #[serde(default)]
    pub enable_media_info: Option<bool>,
    /// When a refresh rescans the disk (`always`, `afterManual`, `never`); read for the AI API's
    /// view of the stored settings only.
    #[serde(default)]
    pub rescan_after_refresh: Option<String>,
    /// "Propers and Repacks": `preferAndUpgrade`, `doNotUpgrade` or `doNotPrefer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_propers_and_repacks: Option<String>,
}

impl MediaManagement {
    /// Whether the *arr holds a PROPER or REPACK above a first release of the same quality: it
    /// then refuses the first release whatever it scores ("Existing file on disk is of equal or
    /// higher revision"; probed with Radarr 6.4.4 and Sonarr 4.0.20, release-filter spec §13).
    /// Only "Do not Prefer" switches that off. `None` when the answer does not say.
    pub fn prefers_revisions(&self) -> Option<bool> {
        match self.download_propers_and_repacks.as_deref()? {
            "doNotPrefer" => Some(false),
            "preferAndUpgrade" | "doNotUpgrade" => Some(true),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRecord {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub event_type: String,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub movie_id: Option<i64>,
    #[serde(default, alias = "albumId", alias = "bookId")]
    pub episode_id: Option<i64>,
    #[serde(default, alias = "artistId", alias = "authorId")]
    pub series_id: Option<i64>,
    /// The download this event belongs to: shared by a grab and the import or failure of it.
    #[serde(default)]
    pub download_id: Option<String>,
    /// The release the event is about, as the indexer named it.
    #[serde(default)]
    pub source_title: Option<String>,
    /// Event details; for a grab, `indexer` names where the release came from.
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

/// Longest indexer name kept.
const INDEXER_MAX: usize = 100;
/// Longest release name kept.
const RELEASE_MAX: usize = 300;
/// Longest release group kept.
const GROUP_MAX: usize = 60;

/// `raw` without control characters, trimmed and cut to `max` characters; `None` when empty.
fn clean(raw: &str, max: usize) -> Option<String> {
    let clean: String = raw.chars().filter(|c| !c.is_control()).take(max).collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_owned())
}

/// The group at the end of a scene-style release name (`Movie.2020.German.DL.1080p.WEB.x264-GROUP`),
/// as the *arr reads it: after the last `-`, a single word. `None` when the name has none.
pub fn release_group_of(title: &str) -> Option<String> {
    let title = title.trim();
    let title = title.strip_suffix(".mkv").or_else(|| title.strip_suffix(".mp4")).unwrap_or(title);
    // A poster's own word is not the group (`…-GROUP-xpost`); there may be more than one.
    let title = (0..3).fold(title, |t, _| crate::filter::title::without_poster_word(t));
    let (_, group) = title.rsplit_once('-')?;
    let group = group.split_once('[').map_or(group, |(g, _)| g).trim();
    let word = !group.is_empty() && group.chars().all(|c| c.is_alphanumeric() || c == '_');
    // A trailing year or resolution ("Title - 2020", "x264-1080p") is not a group.
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let number = digits(group) || group.strip_suffix(['p', 'P']).is_some_and(digits);
    (word && !number).then(|| group.chars().take(GROUP_MAX).collect())
}

impl HistoryRecord {
    pub fn valid(&self) -> bool {
        self.event_type.len() <= 64 && ok_opt(&self.date) && ok_opt(&self.download_id)
    }

    /// The download id, if the event carries a usable one.
    pub fn download(&self) -> Option<&str> {
        self.download_id.as_deref().filter(|d| !d.is_empty())
    }

    /// The indexer of a grab, cleaned for storage and display.
    pub fn indexer(&self) -> Option<String> {
        clean(self.data.as_ref()?.get("indexer")?.as_str()?, INDEXER_MAX)
    }

    /// The release's name, cleaned for storage and display.
    pub fn release(&self) -> Option<String> {
        clean(self.source_title.as_deref()?, RELEASE_MAX)
    }

    /// The release group: the one the *arr parsed (`data.releaseGroup`), else read from the name.
    pub fn release_group(&self) -> Option<String> {
        let parsed = self.data.as_ref().and_then(|d| d.get("releaseGroup")).and_then(|g| g.as_str());
        parsed.and_then(|g| clean(g, GROUP_MAX)).or_else(|| release_group_of(&self.release()?))
    }

    pub fn is_grab(&self) -> bool {
        self.event_type == "grabbed"
    }

    pub fn is_import(&self) -> bool {
        matches!(
            self.event_type.as_str(),
            "downloadFolderImported"
                | "movieFolderImported"
                | "seriesFolderImported"
                // Lidarr: once per album, when all of the download is in. Its `trackFileImported` comes
                // per track, the first of them long before the album is whole.
                | "downloadImported"
                // Readarr and Chaptarr have no event of the whole.
                | "bookFileImported"
        )
    }

    pub fn is_failure(&self) -> bool {
        self.event_type == "downloadFailed"
    }

    /// Events that change the item's file and call for a refetch (SPEC §5.1).
    pub fn touches_file(&self) -> bool {
        self.is_grab()
            || self.is_import()
            || self.is_failure()
            || self.event_type.ends_with("FileDeleted")
            || self.event_type.ends_with("FileRenamed")
            || matches!(
                self.event_type.as_str(),
                "trackFileImported" | "albumImportIncomplete" | "bookImportIncomplete"
            )
    }
}

/// A command as `/api/v3/command` reports it.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub queued: Option<String>,
    #[serde(default)]
    pub body: serde_json::Value,
}

impl Command {
    /// completed, failed, aborted, cancelled or orphaned.
    pub fn finished(&self) -> bool {
        matches!(self.status.as_str(), "completed" | "failed" | "aborted" | "cancelled" | "orphaned")
    }
}

/// One line of `statusMessages` on a queue record.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusMessage {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub messages: Vec<String>,
}

/// A page of `/api/v3/queue`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuePage {
    #[serde(default)]
    pub total_records: i64,
    #[serde(default)]
    pub records: Vec<serde_json::Value>,
}

/// A download in the *arr queue. Sonarr lists one record per episode, all
/// sharing the `download_id` of a season pack.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueRecord {
    pub id: i64,
    #[serde(default)]
    pub download_id: Option<String>,
    #[serde(default)]
    pub movie_id: Option<i64>,
    #[serde(default, alias = "artistId", alias = "authorId")]
    pub series_id: Option<i64>,
    #[serde(default, alias = "albumId", alias = "bookId")]
    pub episode_id: Option<i64>,
    #[serde(default)]
    pub title: Option<String>,
    /// downloading, paused, queued, completed, failed, warning, delay…
    #[serde(default)]
    pub status: String,
    /// ok, warning, error.
    #[serde(default)]
    pub tracked_download_status: Option<String>,
    /// downloading, importBlocked, importPending, importing, imported, failedPending, failed, ignored.
    #[serde(default)]
    pub tracked_download_state: Option<String>,
    #[serde(default)]
    pub status_messages: Vec<StatusMessage>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub size: f64,
    #[serde(default)]
    pub sizeleft: f64,
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub download_client: Option<String>,
    /// The indexer the release was grabbed from, by the *arr's name for it.
    #[serde(default)]
    pub indexer: Option<String>,
    /// What the *arr parsed from the release name when it grabbed it.
    #[serde(default)]
    pub quality: serde_json::Value,
    #[serde(default)]
    pub languages: Vec<serde_json::Value>,
    #[serde(default)]
    pub custom_format_score: Option<i64>,
}

impl QueueRecord {
    /// The library item it is for, as items are stored: a movie, else an episode, scene, album or
    /// book, all kept as `episode`.
    pub fn item(&self, kind: ArrKind) -> Option<(&'static str, i64)> {
        let (item, id) = if kind.movies() { ("movie", self.movie_id) } else { ("episode", self.episode_id) };
        id.filter(|&i| i > 0).map(|i| (item, i))
    }

    /// What predatarr knows about the release before it is downloaded: the
    /// *arr's parse of its name (quality, languages, custom format score), no
    /// mediaInfo and no subtitles. `None` without a quality to judge by.
    pub fn evidence(&self) -> Option<FileEvidence> {
        let q = serde_json::from_value::<QualityModel>(self.quality.clone()).ok()?.quality;
        if q.name.is_empty() {
            return None;
        }
        let release_langs = self
            .languages
            .iter()
            .filter_map(|l| l.get("name").and_then(|n| n.as_str()))
            .map(|n| {
                let raw: String = n.chars().take(32).collect();
                let lang = lang::Lang::parse(&raw);
                Track { raw, lang, declared: false }
            })
            .collect();
        Some(FileEvidence {
            release_name: self.title.clone().filter(|s| !s.is_empty()),
            size: self.size.max(0.0) as i64,
            release_langs,
            quality: QualityInfo {
                resolution: u32::try_from(q.resolution).unwrap_or(0),
                name: q.name,
                source: q.source,
            },
            cf_score: self.custom_format_score.unwrap_or(0),
            ..FileEvidence::default()
        })
    }

    pub fn valid(&self) -> bool {
        self.id > 0
            && ok_opt(&self.download_id)
            && ok_opt(&self.title)
            && ok_opt(&self.tracked_download_status)
            && ok_opt(&self.tracked_download_state)
            && ok_opt(&self.error_message)
            && ok_opt(&self.output_path)
            && ok_opt(&self.download_client)
            && ok_opt(&self.indexer)
            && ok_str(&self.status)
            && self.languages.len() <= MAX_LANGS
            && self.quality.to_string().len() <= MAX_STR
            && self.languages.iter().all(|l| l.to_string().len() <= MAX_STR)
            && self.status_messages.len() <= 64
            && self
                .status_messages
                .iter()
                .all(|m| ok_opt(&m.title) && m.messages.len() <= 64 && m.messages.iter().all(|t| ok_str(t)))
    }

    pub fn state(&self) -> &str {
        self.tracked_download_state.as_deref().unwrap_or("")
    }

    /// Everything the *arr says about the download, lowercased, for keyword checks.
    pub fn messages_lower(&self) -> String {
        let mut out = self.error_message.clone().unwrap_or_default();
        for m in &self.status_messages {
            out.push(' ');
            out.push_str(m.title.as_deref().unwrap_or(""));
            for t in &m.messages {
                out.push(' ');
                out.push_str(t);
            }
        }
        out.to_lowercase()
    }

    /// Bytes still to download, or `None` when the *arr doesn't say.
    pub fn bytes_left(&self) -> Option<i64> {
        (self.size > 0.0 && self.sizeleft >= 0.0).then_some(self.sizeleft as i64)
    }

    /// Grouping key: the download, or the record itself when it has no download id.
    pub fn group_key(&self) -> String {
        match self.download_id.as_deref().filter(|d| !d.is_empty()) {
            Some(d) => format!("d:{d}"),
            None => format!("q:{}", self.id),
        }
    }
}

/// `{ "id": n }` inside a manual-import listing (movie, series, episode).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct IdRef {
    #[serde(default)]
    pub id: i64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Rejection {
    #[serde(default)]
    pub reason: String,
    /// `permanent` or `temporary`.
    #[serde(default, rename = "type")]
    pub kind: String,
}

/// A file the *arr found in a finished download and could import by hand
/// (`GET /api/v3/manualimport`). `quality`, `languages` and the flags are kept
/// as the *arr sent them, so they go back unchanged in the import command.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualImportFile {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub movie: Option<IdRef>,
    #[serde(default)]
    pub series: Option<IdRef>,
    #[serde(default)]
    pub season_number: Option<i64>,
    #[serde(default)]
    pub episodes: Vec<IdRef>,
    #[serde(default)]
    pub quality: serde_json::Value,
    #[serde(default)]
    pub languages: Vec<serde_json::Value>,
    #[serde(default)]
    pub release_group: Option<String>,
    #[serde(default)]
    pub download_id: Option<String>,
    #[serde(default)]
    pub custom_format_score: Option<i64>,
    #[serde(default)]
    pub indexer_flags: Option<serde_json::Value>,
    #[serde(default)]
    pub release_type: Option<serde_json::Value>,
    #[serde(default)]
    pub rejections: Vec<Rejection>,
}

impl ManualImportFile {
    pub fn valid(&self) -> bool {
        (1..=4096).contains(&self.path.len())
            && ok_opt(&self.name)
            && ok_opt(&self.release_group)
            && ok_opt(&self.download_id)
            && self.languages.len() <= MAX_LANGS
            && self.episodes.len() <= 64
            && self.rejections.len() <= 64
            && self.rejections.iter().all(|r| ok_str(&r.reason))
            && self.quality.to_string().len() <= MAX_STR
            && self.languages.iter().all(|l| l.to_string().len() <= MAX_STR)
    }

    pub fn quality_model(&self) -> QualityModel {
        serde_json::from_value(self.quality.clone()).unwrap_or_default()
    }

    pub fn language_names(&self) -> Vec<String> {
        self.languages
            .iter()
            .filter_map(|l| l.get("name").and_then(|n| n.as_str()))
            .map(|n| n.chars().take(32).collect())
            .collect()
    }

    /// What predatarr knows about the file before it is imported: release
    /// languages and quality, but no mediaInfo and no subtitles.
    pub fn evidence(&self) -> FileEvidence {
        let q = self.quality_model().quality;
        FileEvidence {
            relative_path: self.path.rsplit(['/', '\\']).next().unwrap_or("").to_owned(),
            release_name: self.name.clone().filter(|s| !s.is_empty()),
            size: self.size.max(0),
            release_langs: self
                .language_names()
                .into_iter()
                .map(|raw| {
                    let lang = lang::Lang::parse(&raw);
                    Track { raw, lang, declared: false }
                })
                .collect(),
            quality: QualityInfo {
                resolution: u32::try_from(q.resolution).unwrap_or(0),
                name: q.name,
                source: q.source,
            },
            cf_score: self.custom_format_score.unwrap_or(0),
            ..FileEvidence::default()
        }
    }
}

/// A release the *arr found for an item (`GET /api/v3/release`). Only what
/// predatarr judges is read, and how the *arr names it (`guid`, `indexer_id`), which goes back only
/// when a person takes the release (SPEC §6.4).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    #[serde(default)]
    pub guid: Option<String>,
    #[serde(default)]
    pub indexer_id: i64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub indexer: Option<String>,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub quality: serde_json::Value,
    #[serde(default)]
    pub languages: Vec<serde_json::Value>,
    #[serde(default)]
    pub custom_format_score: Option<i64>,
    /// The *arr would not grab it (see `rejections`).
    #[serde(default)]
    pub rejected: bool,
    #[serde(default)]
    pub rejections: Vec<serde_json::Value>,
}

impl Release {
    pub fn valid(&self) -> bool {
        ok_opt(&self.title)
            && ok_opt(&self.indexer)
            && self.languages.len() <= MAX_LANGS
            && self.rejections.len() <= 64
            && self.quality.to_string().len() <= MAX_STR
            && self.languages.iter().all(|l| l.to_string().len() <= MAX_STR)
    }

    pub fn quality_model(&self) -> QualityModel {
        serde_json::from_value(self.quality.clone()).unwrap_or_default()
    }

    pub fn language_names(&self) -> Vec<String> {
        self.languages
            .iter()
            .filter_map(|l| l.get("name").and_then(|n| n.as_str()))
            .map(|n| n.chars().take(32).collect())
            .collect()
    }

    /// The *arr's reasons for rejecting it, as short plain strings.
    pub fn rejection_texts(&self) -> Vec<String> {
        self.rejections
            .iter()
            .filter_map(|r| r.as_str().or_else(|| r.get("reason").and_then(|x| x.as_str())))
            .map(|s| s.chars().filter(|c| !c.is_control()).take(160).collect::<String>())
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// What predatarr can tell of the release before it exists as a file: its
    /// languages and quality, but no mediaInfo and no subtitles.
    pub fn evidence(&self) -> FileEvidence {
        let q = self.quality_model().quality;
        FileEvidence {
            release_name: self.title.clone().filter(|s| !s.is_empty()),
            size: self.size.max(0),
            release_langs: self
                .language_names()
                .into_iter()
                .map(|raw| {
                    let lang = lang::Lang::parse(&raw);
                    Track { raw, lang, declared: false }
                })
                .collect(),
            quality: QualityInfo {
                resolution: u32::try_from(q.resolution).unwrap_or(0),
                name: q.name,
                source: q.source,
            },
            cf_score: self.custom_format_score.unwrap_or(0),
            ..FileEvidence::default()
        }
    }
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueStatus {
    #[serde(default)]
    pub total_count: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qualities_of_one_group_share_a_rank() {
        let p: QualityProfile = serde_json::from_value(serde_json::json!({
            "id": 1, "name": "HD", "upgradeAllowed": true, "cutoff": 1000,
            "items": [
                {"quality": {"id": 4, "name": "HDTV-720p", "resolution": 720}, "items": [], "allowed": true},
                {"id": 1000, "name": "WEB 1080p", "allowed": true, "items": [
                    {"quality": {"id": 15, "name": "WEBRip-1080p", "resolution": 1080}, "items": [], "allowed": true},
                    {"quality": {"id": 3, "name": "WEBDL-1080p", "resolution": 1080}, "items": [], "allowed": true}
                ]},
                {"quality": {"id": 7, "name": "Bluray-1080p", "resolution": 1080}, "items": [], "allowed": true}
            ]
        }))
        .unwrap();
        assert_eq!(p.place("HDTV-720p"), Some((0, true)));
        assert_eq!(p.place("WEBRip-1080p"), Some((1, true)));
        assert_eq!(p.place("WEBDL-1080p"), Some((1, true)));
        assert_eq!(p.place("Bluray-1080p"), Some((2, true)));
        assert_eq!(p.place("Remux-1080p"), None);
    }

    /// The numbers a real Sonarr asked an indexer for (docs/specs/release-filter-probe/scene).
    #[test]
    fn an_episode_is_searched_by_the_numbers_sonarr_asks_for() {
        let asked = |season: i64, episode: i64, scene: Option<(i64, i64)>, alternates: serde_json::Value| {
            let e: Episode = serde_json::from_value(serde_json::json!({
                "id": 1, "seriesId": 1, "seasonNumber": season, "episodeNumber": episode,
                "sceneSeasonNumber": scene.map(|s| s.0), "sceneEpisodeNumber": scene.map(|s| s.1),
            }))
            .unwrap();
            e.search_numbers(&serde_json::from_value::<Vec<AlternateTitle>>(alternates).unwrap())
        };
        let alt = |season: i64, scene: i64, origin: Option<&str>| serde_json::json!([{ "title": "Show", "seasonNumber": season, "sceneSeasonNumber": scene, "sceneOrigin": origin }]);
        let none = serde_json::json!([]);
        assert_eq!(asked(1, 3, None, none.clone()), [], "its own number alone");
        assert_eq!(asked(1, 1, Some((1, 1)), none.clone()), [], "the scene agrees");
        assert_eq!(asked(1, 3, Some((2, 1)), none), [(2, 1)]);
        // An alternate title whose releases count season 2 as 5; it says nothing about season 1.
        assert_eq!(asked(2, 1, None, alt(2, 5, None)), [(2, 1), (5, 1)]);
        assert_eq!(asked(1, 1, None, alt(2, 5, None)), []);
        // Beside scene numbers, the title's season is the scene's, or TVDB's when its origin says so.
        assert_eq!(asked(2, 1, Some((3, 1)), alt(3, 7, None)), [(3, 1), (7, 1)]);
        assert_eq!(asked(2, 4, Some((3, 1)), alt(2, 7, Some("tvdb"))), [(3, 1), (7, 4)]);
        assert_eq!(asked(1, 3, Some((2, 1)), alt(2, 7, Some("tvdb"))), [(2, 1)]);
        // A title for the whole series changes nothing, unless it follows TVDB beside scene numbers.
        assert_eq!(asked(1, 3, None, alt(-1, -1, None)), []);
        assert_eq!(asked(1, 3, Some((2, 1)), alt(-1, -1, Some("tvdb"))), [(2, 1), (1, 3)]);
    }

    #[test]
    fn release_groups() {
        for (title, group) in [
            ("Movie.2020.German.DL.1080p.WEB.x264-GROUP", Some("GROUP")),
            ("Show.S01E02.German.720p.WEB.h264-abTV.mkv", Some("abTV")),
            ("Movie.2020.1080p.BluRay.x264-SPARKS[rarbg]", Some("SPARKS")),
            ("Movie.2020.1080p.WEB.x264-GROUP-xpost", Some("GROUP")),
            ("[Group] Show - 05 [1080p]-xpost", None),
            ("Movie - 2020", None),
            ("Movie.2020.x264-1080p", None),
            ("Movie.2020.German.1080p.WEB", None),
            ("Movie.2020-Some Group", None),
        ] {
            assert_eq!(release_group_of(title).as_deref(), group, "{title}");
        }
        let ev = |data: serde_json::Value| HistoryRecord {
            id: None,
            event_type: "grabbed".into(),
            date: None,
            movie_id: Some(1),
            episode_id: None,
            series_id: None,
            download_id: None,
            source_title: Some("Movie.2020.German.1080p.WEB.x264-NAME\u{7}".into()),
            data: Some(data),
        };
        assert_eq!(ev(serde_json::json!({ "releaseGroup": "Parsed" })).release_group().as_deref(), Some("Parsed"));
        assert_eq!(ev(serde_json::json!({})).release_group().as_deref(), Some("NAME"));
        assert_eq!(ev(serde_json::json!({})).release().as_deref(), Some("Movie.2020.German.1080p.WEB.x264-NAME"));
    }

    #[test]
    fn poster_paths_are_restricted() {
        let img = |url: &str| vec![Image { cover_type: "poster".into(), url: Some(url.into()) }];
        assert_eq!(
            poster_path(&img("/MediaCover/12/poster.jpg?lastWrite=1")).as_deref(),
            Some("/MediaCover/12/poster.jpg")
        );
        for bad in [
            "https://evil/MediaCover/1/p.jpg",
            "//evil/MediaCover/1/p.jpg",
            "/MediaCover/../api/v3/system",
            "/radarr/MediaCover/../../api/v3/system",
            "/api/v3/x",
            "/MediaCover/1/p q.jpg",
        ] {
            assert_eq!(poster_path(&img(bad)), None, "{bad}");
        }
    }

    #[test]
    fn covers_are_fetched_through_the_api_route() {
        assert_eq!(cover_api_path("/MediaCover/12/poster.jpg").as_deref(), Some("/api/v3/mediacover/12/poster.jpg"));
        assert_eq!(cover_api_path("/api/v3/x"), None);
    }

    #[test]
    fn media_file_evidence() {
        let f: MediaFile = serde_json::from_value(serde_json::json!({
            "id": 3, "relativePath": "Movie (2020)/Movie (2020).mkv", "size": 10,
            "languages": [{"id": 4, "name": "German"}, {"id": 1, "name": "English"}],
            "quality": {"quality": {"id": 7, "name": "Bluray-1080p", "source": "bluray", "resolution": 1080}},
            "customFormatScore": 25, "qualityCutoffNotMet": true,
            "mediaInfo": {"audioLanguages": "ger/eng", "subtitles": ""},
            "sceneName": "Movie.2020.German.DL.1080p"
        }))
        .unwrap();
        assert!(f.valid());
        assert_eq!(f.video_stem(), Some("Movie (2020)"));
        let e = f.evidence();
        assert_eq!(e.audio_langs().iter().map(|l| l.to_string()).collect::<Vec<_>>(), ["deu", "eng"]);
        assert_eq!(e.embedded_subs.as_deref(), Some(&[][..]));
        assert_eq!(e.quality.resolution, 1080);
        assert!(e.cutoff_not_met);
        assert_eq!(e.release_langs[0].lang.map(|l| l.to_string()).as_deref(), Some("deu"));

        let no_info: MediaFile = serde_json::from_value(serde_json::json!({ "id": 1 })).unwrap();
        assert_eq!(no_info.evidence().audio, None);
        // A first release: nothing about a revision is stored, so old rows read the same.
        assert!(!e.revised);
        assert!(!serde_json::to_string(&e).unwrap().contains("revised"));
    }

    #[test]
    fn a_files_revision_is_read_as_the_arr_gives_it() {
        let file = |revision: serde_json::Value| {
            let f: MediaFile = serde_json::from_value(serde_json::json!({
                "id": 3, "quality": { "quality": { "id": 7, "name": "Bluray-1080p" }, "revision": revision }
            }))
            .unwrap();
            f.evidence()
        };
        assert!(!file(serde_json::json!({ "version": 1, "real": 0, "isRepack": false })).revised);
        assert!(file(serde_json::json!({ "version": 2, "real": 0, "isRepack": false })).revised, "a PROPER");
        assert!(file(serde_json::json!({ "version": 2, "real": 0, "isRepack": true })).revised, "a REPACK");
        assert!(file(serde_json::json!({ "version": 1, "real": 1 })).revised, "a REAL");
        assert!(!file(serde_json::json!({})).revised, "nothing said: a first release");
        let stored = serde_json::to_string(&file(serde_json::json!({ "version": 2 }))).unwrap();
        assert!(serde_json::from_str::<FileEvidence>(&stored).unwrap().revised);

        let prefers = |v: serde_json::Value| serde_json::from_value::<MediaManagement>(v).unwrap().prefers_revisions();
        assert_eq!(prefers(serde_json::json!({ "downloadPropersAndRepacks": "preferAndUpgrade" })), Some(true));
        assert_eq!(prefers(serde_json::json!({ "downloadPropersAndRepacks": "doNotUpgrade" })), Some(true));
        assert_eq!(prefers(serde_json::json!({ "downloadPropersAndRepacks": "doNotPrefer" })), Some(false));
        assert_eq!(prefers(serde_json::json!({ "downloadPropersAndRepacks": "somethingNew" })), None);
        assert_eq!(prefers(serde_json::json!({})), None);
    }

    #[test]
    fn invalid_records() {
        let long = "x".repeat(MAX_STR + 1);
        let m: Movie = serde_json::from_value(serde_json::json!({ "id": 1, "title": long })).unwrap();
        assert!(!m.valid());
        let m: Movie = serde_json::from_value(serde_json::json!({ "id": 0, "title": "x" })).unwrap();
        assert!(!m.valid());
        let langs: Vec<_> = (0..65).map(|i| serde_json::json!({"id": i, "name": "English"})).collect();
        let f: MediaFile = serde_json::from_value(serde_json::json!({ "id": 1, "languages": langs })).unwrap();
        assert!(!f.valid());
    }

    #[test]
    fn profile_cutoff_and_language_formats() {
        let p: QualityProfile = serde_json::from_value(serde_json::json!({
            "id": 1, "name": "HD", "upgradeAllowed": true, "cutoff": 1001, "cutoffFormatScore": 100,
            "items": [
                {"quality": {"id": 4, "name": "HDTV-720p", "resolution": 720}, "items": [], "allowed": true},
                {"id": 1001, "name": "WEB 1080p", "items": [
                    {"quality": {"id": 3, "name": "WEBDL-1080p", "resolution": 1080}, "items": [], "allowed": true},
                    {"quality": {"id": 15, "name": "WEBRip-1080p", "resolution": 1080}, "items": [], "allowed": true}
                ], "allowed": true}
            ],
            "formatItems": [{"format": 9, "name": "German", "score": 100}]
        }))
        .unwrap();
        assert_eq!(p.cutoff_resolution(), Some(1080));

        let cf: CustomFormat = serde_json::from_value(serde_json::json!({
            "id": 9, "name": "German",
            "specifications": [
                {"implementation": "LanguageSpecification", "negate": false, "fields": [{"name": "value", "value": 4}]},
                {"implementation": "LanguageSpecification", "negate": true, "fields": [{"name": "value", "value": 1}]},
                {"implementation": "ReleaseTitleSpecification", "negate": false, "fields": [{"name": "value", "value": "x"}]}
            ]
        }))
        .unwrap();
        assert_eq!(cf.language_ids(), [4]);
    }

    #[test]
    fn folder_listings_yield_each_files_subtitles() {
        let listing: FsListing = serde_json::from_value(serde_json::json!({ "files": [
            { "type": "file", "name": "Show - S01E01.de.srt" },
            { "type": "file", "name": "Show - S01E01.en.forced.ass" },
            { "type": "file", "name": "Show - S01E010.fr.srt" },
            { "type": "file", "name": "Show - S01E01.mkv" },
            { "type": "folder", "name": "Show - S01E01.es.srt" }
        ] }))
        .unwrap();
        let names = listing.subtitle_names();
        assert_eq!(names.len(), 3);
        let subs = subtitles_for(&names, "Show - S01E01");
        let langs: Vec<_> = subs.iter().map(|s| (s.lang.map(|l| l.to_string()), s.forced)).collect();
        assert_eq!(langs, [(Some("deu".into()), false), (Some("eng".into()), true)], "E010 is another episode");
        let f: MediaFile =
            serde_json::from_value(serde_json::json!({ "id": 1, "path": "/tv/Show/Season 01/Show - S01E01.mkv" }))
                .unwrap();
        assert_eq!(f.directory(), Some("/tv/Show/Season 01/"));
    }

    #[test]
    fn a_files_folder_ends_as_the_arrs_system_writes_it() {
        let dir = |path: &str| {
            let f: MediaFile = serde_json::from_value(serde_json::json!({ "id": 1, "path": path })).unwrap();
            f.directory().map(str::to_owned)
        };
        assert_eq!(dir("/tv/Show/S01E01.mkv").as_deref(), Some("/tv/Show/"));
        assert_eq!(dir("/S01E01.mkv").as_deref(), Some("/"));
        // A backslash is part of a name here, not a folder.
        assert_eq!(dir(r"/tv/AC\DC/S01E01.mkv").as_deref(), Some(r"/tv/AC\DC/"));
        assert_eq!(dir(r"D:\TV\Show\Season 01\S01E01.mkv").as_deref(), Some(r"D:\TV\Show\Season 01\"));
        assert_eq!(dir(r"\\nas\tv\Show\S01E01.mkv").as_deref(), Some(r"\\nas\tv\Show\"));
        for none in ["", "S01E01.mkv", "tv/S01E01.mkv", "D:S01E01.mkv", r"5:\x.mkv"] {
            assert_eq!(dir(none), None, "{none}");
        }
    }

    /// As Radarr 7.0.3 and Sonarr 4.0.20 answer with and without a URL base.
    #[test]
    fn covers_are_found_under_a_url_base_and_know_when_they_changed() {
        let img = |url: &str| vec![Image { cover_type: "poster".into(), url: Some(url.into()) }];
        let found = |url: &str| cover(&img(url), "poster").map(|(path, version)| format!("{path} {version}"));
        for (url, want) in [
            ("/MediaCover/1/poster.jpg?lastWrite=639338357115880000", "/MediaCover/1/poster.jpg 639338357115880000"),
            ("/sonarr/MediaCover/1/poster.jpg?lastWrite=63933", "/MediaCover/1/poster.jpg 63933"),
            ("/radarr/MediaCover/1/poster.jpg?h=340a5ffa546ac99b1ece", "/MediaCover/1/poster.jpg 340a5ffa546ac99b1ece"),
            ("/apps/tv/MediaCover/1/clearlogo.png", "/MediaCover/1/clearlogo.png 0"),
            ("/MediaCover/MediaCover/1/poster.jpg?h=ab", "/MediaCover/1/poster.jpg ab"),
            // The version names a file: only plain characters.
            ("/MediaCover/1/poster.jpg?h=../../x", "/MediaCover/1/poster.jpg 0"),
            ("/MediaCover/1/poster.jpg?h=", "/MediaCover/1/poster.jpg 0"),
        ] {
            assert_eq!(found(url).as_deref(), Some(want), "{url}");
        }
    }

    #[test]
    fn version_major() {
        let s = SystemStatus { app_name: None, version: "5.14.0.9383".into() };
        assert_eq!(s.major(), Some(5));
    }

    #[test]
    fn arr_indexers_keep_only_url_and_multi_languages() {
        let raw = serde_json::json!([
            { "implementation": "Torznab", "fields": [
                { "name": "baseUrl", "value": "https://p/torznab/1/2" }, { "name": "apiKey", "value": "SECRETKEY" },
                { "name": "multiLanguages", "value": [4, 2] } ] },
            { "implementation": "Newznab", "fields": [ { "name": "baseUrl", "value": "https://p/torznab/1/3" } ] },
            { "implementation": "HDBits", "fields": [ { "name": "baseUrl", "value": "https://hdbits" } ] },
            { "implementation": "Torznab", "fields": [ { "name": "multiLanguages", "value": [1] } ] },
        ]);
        let got = ArrIndexer::from_list(raw.as_array().unwrap());
        assert_eq!(
            got,
            vec![
                ArrIndexer { id: 0, base_url: "https://p/torznab/1/2".into(), multi_languages: vec![4, 2] },
                ArrIndexer { id: 0, base_url: "https://p/torznab/1/3".into(), multi_languages: vec![] },
            ]
        );
        assert!(!serde_json::to_string(&got).unwrap().contains("SECRET"));
    }

    #[test]
    fn size_limits_and_release_profiles_as_listed() {
        let raw = serde_json::json!([
            { "id": 1, "quality": { "id": 3, "name": "WEBDL-1080p" }, "minSize": 10.3, "maxSize": 33.35, "preferredSize": 20 },
            { "id": 2, "quality": { "id": 4, "name": "HDTV-720p" }, "minSize": 0, "maxSize": null },
            { "id": 3, "quality": { "id": 5, "name": "Odd" }, "minSize": "ten" },
            { "id": 4 }
        ]);
        let limit = |q: &str, min, max| SizeLimit { quality: q.into(), min, max };
        assert_eq!(
            SizeLimit::from_list(raw.as_array().unwrap()),
            [limit("WEBDL-1080p", Some(10.3), Some(33.35)), limit("HDTV-720p", Some(0.0), None)]
        );
        let raw = serde_json::json!([
            { "id": 1, "name": "Words", "enabled": true, "required": ["a"], "ignored": ["/b/i"], "indexerId": 2, "tags": [3] },
            { "id": 2, "enabled": true, "required": null, "ignored": [], "indexerId": 0, "tags": [] },
            { "id": 3, "enabled": false, "required": ["a"], "ignored": [], "indexerId": 0, "tags": [] },
            { "id": 4, "enabled": true, "required": "a", "ignored": [], "indexerId": 0, "tags": [] },
            { "id": 5, "enabled": true, "required": ["a"], "ignored": [], "excludedTags": [], "new": 0 },
            { "id": 6, "enabled": true, "required": ["a"], "ignored": [], "excludedTags": [4] }
        ]);
        let got = ReleaseProfile::from_list(raw.as_array().unwrap());
        let brief: Vec<_> = got.iter().map(|p| (p.id, p.required.len(), p.indexer_id, p.unfamiliar)).collect();
        assert_eq!(brief, [(1, 1, 2, false), (2, 0, 0, false), (5, 1, 0, false), (6, 1, 0, true)]);
        assert_eq!((got[0].ignored[0].as_str(), &got[0].tags), ("/b/i", &vec![3]));
    }
}
