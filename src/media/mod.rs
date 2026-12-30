//! The library browser (docs/specs/library-browser.md): what predatarr keeps of every movie and
//! series beyond what the hunt evaluates, and the images it caches for them.

pub mod formats;
pub mod images;
pub mod storage;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::arr::models::{Episode, MediaFile, Movie, Series, TitleInfo, cover};

/// Cover types predatarr caches, in the order the *arr lists them.
pub const COVERS: &[&str] = &["poster", "fanart", "banner", "clearlogo"];

/// Characters kept of an overview.
const OVERVIEW_MAX: usize = 4000;
/// Characters kept of a short text (a genre, a codec, a studio).
const SHORT_MAX: usize = 128;
/// Characters kept of a path or file name.
const PATH_MAX: usize = 1024;
const GENRES_MAX: usize = 16;
const ALTERNATES_MAX: usize = 24;
const SEASONS_MAX: usize = 256;

/// A cover image of a title: where the *arr serves it and the version that changes with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CoverRef {
    #[serde(rename = "type")]
    pub cover_type: String,
    pub path: String,
    pub version: String,
}

/// One rating of a title.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct RatingInfo {
    /// `imdb`, `tmdb`, `metacritic`, `rottenTomatoes`, `trakt`, or the app that names no source:
    /// `sonarr`, `lidarr`, `readarr`, `chaptarr`.
    pub source: String,
    /// 0–10 (IMDb, TMDb, Trakt, Sonarr) or 0–100 (Metacritic, Rotten Tomatoes).
    pub value: f64,
    pub votes: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SeasonInfo {
    pub number: i64,
    pub monitored: bool,
    /// Monitored episodes that aired or have a file.
    pub episode_count: i64,
    pub file_count: i64,
    pub total_episode_count: i64,
    pub size_on_disk: i64,
}

/// What the detail page shows of a title beyond its list columns.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LibraryInfo {
    pub overview: Option<String>,
    pub original_title: Option<String>,
    pub original_language: Option<String>,
    pub genres: Vec<String>,
    /// Minutes.
    pub runtime: Option<i64>,
    pub certification: Option<String>,
    /// Radarr's studio or Sonarr's network.
    pub studio: Option<String>,
    /// Sonarr: `standard`, `daily` or `anime`.
    pub series_type: Option<String>,
    /// The folder in the *arr's filesystem.
    pub path: Option<String>,
    pub title_slug: Option<String>,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub collection: Option<String>,
    pub youtube_trailer_id: Option<String>,
    pub website: Option<String>,
    pub in_cinemas: Option<i64>,
    pub digital_release: Option<i64>,
    pub physical_release: Option<i64>,
    pub first_aired: Option<i64>,
    pub last_aired: Option<i64>,
    pub next_airing: Option<i64>,
    pub ratings: Vec<RatingInfo>,
    pub tags: Vec<i64>,
    pub alternate_titles: Vec<String>,
    pub seasons: Vec<SeasonInfo>,
}

/// A movie file or episode file as the detail page shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct FileDetail {
    /// The *arr's file id.
    pub id: i64,
    pub season: Option<i64>,
    pub relative_path: String,
    pub size: i64,
    pub quality: String,
    pub resolution: Option<i64>,
    pub languages: Vec<String>,
    /// As the *arr's media info lists them, e.g. `eng/ger`.
    pub audio_languages: Option<String>,
    pub subtitles: Option<String>,
    pub video_codec: Option<String>,
    pub video_dynamic_range: Option<String>,
    pub video_bit_depth: Option<i64>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<f64>,
    /// `1920x1080`.
    pub media_resolution: Option<String>,
    /// `1:58:22`.
    pub run_time: Option<String>,
    pub release_group: Option<String>,
    pub scene_name: Option<String>,
    pub edition: Option<String>,
    pub date_added: Option<i64>,
    pub custom_format_score: Option<i64>,
    pub cutoff_not_met: Option<bool>,
}

/// A movie or series as `library_title` stores it.
#[derive(Debug, Clone, PartialEq)]
pub struct TitleRecord {
    /// `movie` or `series`.
    pub kind: &'static str,
    pub arr_id: i64,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i64>,
    pub monitored: bool,
    pub status: Option<String>,
    /// `,Action,Drama,` (empty when none).
    pub genres: String,
    pub quality_profile_id: Option<i64>,
    pub size_on_disk: i64,
    pub file_count: i64,
    pub wanted_count: i64,
    pub rating: Option<f64>,
    pub released_at: Option<i64>,
    pub added_at: Option<i64>,
    pub images: Vec<CoverRef>,
    pub detail: LibraryInfo,
}

/// A file as `library_file` stores it.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRecord {
    /// Of the title: `movie` or `series`.
    pub kind: &'static str,
    pub title_arr_id: i64,
    pub detail: FileDetail,
}

/// The total of byte sizes an *arr reported: negatives count as 0 and the sum stops at
/// `i64::MAX`, so hostile or broken values can't wrap it (or panic a debug build).
pub(crate) fn sum_sizes(sizes: impl IntoIterator<Item = i64>) -> i64 {
    sizes.into_iter().map(|s| s.max(0)).fold(0, i64::saturating_add)
}

fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => s[..at].to_owned(),
        None => s.to_owned(),
    }
}

fn text(s: Option<&str>, max: usize) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(|s| clip(s, max))
}

/// RFC 3339, or a bare `YYYY-MM-DD` (UTC midnight).
pub fn parse_time(s: Option<&str>) -> Option<i64> {
    let s = s?;
    crate::date::parse_rfc3339(s).or_else(|| crate::date::parse_ymd(s))
}

fn images(images: &[crate::arr::models::Image]) -> Vec<CoverRef> {
    COVERS
        .iter()
        .filter_map(|&t| cover(images, t).map(|(path, version)| CoverRef { cover_type: t.to_owned(), path, version }))
        .collect()
}

/// Radarr's per-source ratings, or Sonarr's single one.
fn ratings(raw: &serde_json::Value) -> Vec<RatingInfo> {
    fn one(source: &str, v: &serde_json::Value) -> Option<RatingInfo> {
        let value = v.get("value")?.as_f64().filter(|x| x.is_finite() && (0.0..=100.0).contains(x))?;
        // A source the title has no rating from lists 0 with no votes.
        let votes = v.get("votes").and_then(serde_json::Value::as_i64).filter(|&n| n >= 0);
        (value > 0.0).then(|| RatingInfo { source: source.to_owned(), value, votes })
    }
    if raw.get("value").is_some() {
        let app = raw.get("source").and_then(serde_json::Value::as_str);
        let app = app.filter(|a| OWN_RATING.contains(a)).unwrap_or("sonarr");
        return one(app, raw).into_iter().collect();
    }
    ["imdb", "tmdb", "metacritic", "rottenTomatoes", "trakt"].iter().filter_map(|s| one(s, raw.get(*s)?)).collect()
}

/// The apps that list one rating without its source.
const OWN_RATING: [&str; 4] = ["sonarr", "lidarr", "readarr", "chaptarr"];

/// The 0–10 rating the grid sorts by: the first of IMDb, TMDb, Trakt, the app's own.
fn headline(ratings: &[RatingInfo]) -> Option<f64> {
    ["imdb", "tmdb", "trakt"]
        .iter()
        .chain(&OWN_RATING)
        .find_map(|s| ratings.iter().find(|r| r.source == *s))
        .map(|r| r.value)
        .filter(|v| *v <= 10.0)
}

fn genres(info: &TitleInfo) -> Vec<String> {
    info.genres
        .iter()
        .filter_map(|g| text(Some(g), 64))
        // The column separates them by commas.
        .map(|g| g.replace(',', " "))
        .take(GENRES_MAX)
        .collect()
}

fn genre_column(genres: &[String]) -> String {
    if genres.is_empty() { String::new() } else { format!(",{},", genres.join(",")) }
}

fn detail(
    info: &TitleInfo,
    original_title: Option<&str>,
    original_language: Option<&str>,
    ids: (Option<String>, Option<i64>, Option<i64>),
    tags: &[i64],
    alternates: impl Iterator<Item = String>,
) -> LibraryInfo {
    let mut alternate_titles: Vec<String> = Vec::new();
    for t in alternates.filter_map(|t| text(Some(&t), 256)) {
        if !alternate_titles.contains(&t) && alternate_titles.len() < ALTERNATES_MAX {
            alternate_titles.push(t);
        }
    }
    let dated = info.in_cinemas.is_some() || info.digital_release.is_some() || info.physical_release.is_some();
    let only_date = info.release_date.as_deref().filter(|_| !dated);
    LibraryInfo {
        overview: text(info.overview.as_deref(), OVERVIEW_MAX),
        original_title: text(original_title, 256),
        original_language: text(original_language, 64),
        genres: genres(info),
        runtime: info.runtime.filter(|&r| r > 0 && r < 100_000),
        certification: text(info.certification.as_deref(), 32),
        studio: text(info.studio.as_deref().or(info.network.as_deref()), SHORT_MAX),
        series_type: text(info.series_type.as_deref(), 32),
        path: text(info.path.as_deref(), PATH_MAX),
        title_slug: text(info.title_slug.as_deref(), 256)
            // Whisparr 3 has a `tmdb:9002`.
            .filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b':')),
        imdb_id: ids.0.filter(|i| i.len() <= 16 && i.starts_with("tt")),
        tmdb_id: ids.1.filter(|&i| i > 0),
        tvdb_id: ids.2.filter(|&i| i > 0),
        collection: info.collection.as_ref().and_then(|c| text(c.title.as_deref(), 256)),
        youtube_trailer_id: text(info.youtube_trailer_id.as_deref(), 32)
            .filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))),
        website: text(info.website.as_deref(), 512).filter(|w| w.starts_with("https://") || w.starts_with("http://")),
        in_cinemas: parse_time(info.in_cinemas.as_deref()),
        digital_release: parse_time(info.digital_release.as_deref().or(only_date)),
        physical_release: parse_time(info.physical_release.as_deref()),
        first_aired: parse_time(info.first_aired.as_deref()),
        last_aired: parse_time(info.last_aired.as_deref()),
        next_airing: parse_time(info.next_airing.as_deref()),
        ratings: ratings(&info.ratings),
        tags: tags.iter().copied().take(64).collect(),
        alternate_titles,
        seasons: Vec::new(),
    }
}

fn sort_title(sort: &Option<String>, title: &str) -> String {
    sort.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| title.to_lowercase())
}

/// A movie's library record and its file, if it has one.
pub fn movie(m: &Movie) -> (TitleRecord, Option<FileRecord>) {
    let detail = detail(
        &m.info,
        m.original_title.as_deref(),
        m.original_language.as_ref().map(|l| l.name.as_str()),
        (m.imdb_id.clone(), m.tmdb_id, None),
        &m.tags,
        m.alternate_titles.iter().map(|a| a.title.clone()),
    );
    let file = m.movie_file.as_ref().filter(|f| f.id > 0).map(|f| FileRecord {
        kind: "movie",
        title_arr_id: m.id,
        detail: file_detail(f, None),
    });
    let released = [detail.in_cinemas, detail.digital_release, detail.physical_release].into_iter().flatten().min();
    let rec = TitleRecord {
        kind: "movie",
        arr_id: m.id,
        title: m.title.clone(),
        sort_title: sort_title(&m.sort_title, &m.title),
        year: m.year.filter(|&y| y > 0),
        monitored: m.monitored,
        status: text(m.info.status.as_deref(), 32),
        genres: genre_column(&detail.genres),
        quality_profile_id: Some(m.quality_profile_id).filter(|&p| p > 0),
        size_on_disk: m.info.size_on_disk.or(file.as_ref().map(|f| f.detail.size)).unwrap_or(0).max(0),
        file_count: i64::from(file.is_some()),
        wanted_count: i64::from(m.monitored || file.is_some()),
        rating: headline(&detail.ratings),
        released_at: released,
        added_at: parse_time(m.added.as_deref()),
        images: images(&m.images),
        detail,
    };
    (rec, file)
}

/// A series' library record and its files. Counts come from the series' statistics, or, when the
/// *arr sent none, from the episodes and files read with it.
pub fn series(s: &Series, episodes: &[Episode], files: &[MediaFile], now: i64) -> (TitleRecord, Vec<FileRecord>) {
    let mut detail = detail(
        &s.info,
        None,
        s.original_language.as_ref().map(|l| l.name.as_str()),
        (s.imdb_id.clone(), s.tmdb_id, s.tvdb_id),
        &s.tags,
        s.alternate_titles.iter().map(|a| a.title.clone()),
    );
    detail.seasons = s
        .info
        .seasons
        .iter()
        .filter(|se| se.season_number >= 0)
        .take(SEASONS_MAX)
        .map(|se| {
            let st = se.statistics.clone().unwrap_or_default();
            SeasonInfo {
                number: se.season_number,
                monitored: se.monitored,
                episode_count: st.episode_count.unwrap_or(0).max(0),
                file_count: st.episode_file_count.unwrap_or(0).max(0),
                total_episode_count: st.total_episode_count.unwrap_or(0).max(0),
                size_on_disk: st.size_on_disk.unwrap_or(0).max(0),
            }
        })
        .collect();
    let stats = s.info.statistics.clone().unwrap_or_default();
    let wanted = episodes
        .iter()
        .filter(|e| {
            e.has_file
                || (s.monitored && e.monitored && parse_time(e.air_date_utc.as_deref()).is_some_and(|t| t <= now))
        })
        .count() as i64;
    let files: Vec<FileRecord> = files
        .iter()
        .map(|f| FileRecord { kind: "series", title_arr_id: s.id, detail: file_detail(f, f.season_number) })
        .collect();
    let rec = TitleRecord {
        kind: "series",
        arr_id: s.id,
        title: s.title.clone(),
        sort_title: sort_title(&s.sort_title, &s.title),
        year: s.year.filter(|&y| y > 0),
        monitored: s.monitored,
        status: text(s.info.status.as_deref(), 32),
        genres: genre_column(&detail.genres),
        quality_profile_id: Some(s.quality_profile_id).filter(|&p| p > 0),
        size_on_disk: stats.size_on_disk.unwrap_or_else(|| sum_sizes(files.iter().map(|f| f.detail.size))).max(0),
        file_count: stats.episode_file_count.unwrap_or(files.len() as i64).max(0),
        wanted_count: stats.episode_count.unwrap_or(wanted).max(0),
        rating: headline(&detail.ratings),
        released_at: detail.first_aired,
        added_at: parse_time(s.added.as_deref()),
        images: images(&s.images),
        detail,
    };
    (rec, files)
}

fn file_detail(f: &MediaFile, season: Option<i64>) -> FileDetail {
    let mi = f.media_info.clone().unwrap_or_default();
    FileDetail {
        id: f.id,
        season,
        relative_path: clip(&f.relative_path, PATH_MAX),
        size: f.size.max(0),
        quality: clip(&f.quality.quality.name, 64),
        resolution: Some(f.quality.quality.resolution).filter(|&r| r > 0),
        languages: f.languages.iter().filter_map(|l| text(Some(&l.name), 32)).take(16).collect(),
        audio_languages: text(mi.audio_languages.as_deref(), SHORT_MAX),
        subtitles: text(mi.subtitles.as_deref(), 256),
        video_codec: text(mi.video_codec.as_deref(), 32),
        video_dynamic_range: text(mi.video_dynamic_range_type.as_deref(), 32),
        video_bit_depth: mi.video_bit_depth.filter(|&b| b > 0 && b <= 64),
        audio_codec: text(mi.audio_codec.as_deref(), 32),
        audio_channels: mi.audio_channels.filter(|c| c.is_finite() && *c > 0.0 && *c <= 64.0),
        media_resolution: text(mi.resolution.as_deref(), 32),
        run_time: text(mi.run_time.as_deref(), 32),
        release_group: text(f.release_group.as_deref(), SHORT_MAX),
        scene_name: text(f.scene_name.as_deref(), 512),
        edition: text(f.edition.as_deref(), SHORT_MAX),
        date_added: parse_time(f.date_added.as_deref()),
        custom_format_score: f.custom_format_score,
        cutoff_not_met: f.quality_cutoff_not_met,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reported_sizes_add_up_without_wrapping() {
        assert_eq!(sum_sizes([1, 2, 3]), 6);
        assert_eq!(sum_sizes([9_000_000_000_000_000_000, 9_000_000_000_000_000_000]), i64::MAX);
        assert_eq!(sum_sizes([-5, 10]), 10);
        assert_eq!(sum_sizes([]), 0);
    }

    fn movie_json() -> serde_json::Value {
        serde_json::json!({
            "id": 7, "title": "Arrival", "sortTitle": "arrival", "year": 2016, "monitored": true,
            "qualityProfileId": 3, "tags": [2], "added": "2024-01-01T00:00:00Z", "hasFile": true,
            "overview": "Linguist meets heptapods.", "status": "released", "genres": ["Drama", "Science, Fiction"],
            "runtime": 116, "certification": "PG-13", "studio": "Paramount", "inCinemas": "2016-11-10T00:00:00Z",
            "digitalRelease": "2017-01-31T00:00:00Z", "sizeOnDisk": 9000, "titleSlug": "329865",
            "imdbId": "tt2543164", "tmdbId": 329865, "youtubeTrailerId": "tFMo3UJ4B4g",
            "ratings": { "imdb": { "value": 7.9, "votes": 800000 }, "tmdb": { "value": 7.6, "votes": 17000 },
                         "metacritic": { "value": 0, "votes": 0 } },
            "images": [
                { "coverType": "poster", "url": "/MediaCover/7/poster.jpg?lastWrite=638000000000000000" },
                { "coverType": "fanart", "url": "/MediaCover/7/fanart.jpg" },
                { "coverType": "banner", "url": "https://image.tmdb.org/t/p/original/x.jpg" }
            ],
            "movieFile": { "id": 70, "relativePath": "Arrival (2016).mkv", "size": 8000,
                "quality": { "quality": { "id": 7, "name": "Bluray-1080p", "resolution": 1080 } },
                "mediaInfo": { "audioLanguages": "eng", "subtitles": "eng/ger", "videoCodec": "x265",
                               "audioChannels": 5.1, "resolution": "1920x800", "runTime": "1:56:10",
                               "videoDynamicRangeType": "HDR10", "videoBitDepth": 10 },
                "releaseGroup": "GRP", "dateAdded": "2024-02-01T00:00:00Z" }
        })
    }

    #[test]
    fn a_movie_becomes_a_record_and_a_file() {
        let m: Movie = serde_json::from_value(movie_json()).unwrap();
        assert!(m.valid());
        let (rec, file) = movie(&m);
        assert_eq!(
            (rec.kind, rec.arr_id, rec.file_count, rec.wanted_count, rec.size_on_disk),
            ("movie", 7, 1, 1, 9000)
        );
        assert_eq!(rec.genres, ",Drama,Science  Fiction,");
        assert_eq!(rec.rating, Some(7.9));
        assert_eq!(rec.released_at, Some(1_478_736_000));
        assert_eq!(rec.detail.ratings.len(), 2, "a zero rating is no rating");
        assert_eq!(rec.detail.studio.as_deref(), Some("Paramount"));
        // Only local covers are kept; a missing lastWrite is version 0.
        let covers: Vec<(&str, &str)> =
            rec.images.iter().map(|c| (c.cover_type.as_str(), c.version.as_str())).collect();
        assert_eq!(covers, [("poster", "638000000000000000"), ("fanart", "0")]);
        let f = file.unwrap().detail;
        assert_eq!(
            (f.id, f.video_codec.as_deref(), f.audio_channels, f.video_bit_depth),
            (70, Some("x265"), Some(5.1), Some(10))
        );
        assert_eq!(f.release_group.as_deref(), Some("GRP"));
    }

    #[test]
    fn odd_library_fields_never_sink_a_record() {
        let mut v = movie_json();
        v["genres"] = serde_json::json!("Drama");
        v["runtime"] = serde_json::json!("116");
        v["ratings"] = serde_json::json!([1, 2]);
        v["movieFile"]["mediaInfo"]["audioChannels"] = serde_json::json!("5.1");
        v["movieFile"]["releaseGroup"] = serde_json::json!(5);
        let m: Movie = serde_json::from_value(v).unwrap();
        let (rec, file) = movie(&m);
        assert!(rec.detail.genres.is_empty() && rec.detail.runtime.is_none() && rec.detail.ratings.is_empty());
        let f = file.unwrap().detail;
        assert_eq!((f.audio_channels, f.release_group), (None, None));
        // The hunt still reads the file.
        assert_eq!(m.movie_file.unwrap().quality.quality.resolution, 1080);
    }

    #[test]
    fn a_series_counts_from_its_statistics_or_its_episodes() {
        let v = serde_json::json!({
            "id": 3, "title": "The Show", "monitored": true, "qualityProfileId": 1, "network": "HBO",
            "status": "continuing", "firstAired": "2019-01-01", "ratings": { "votes": 10, "value": 8.4 },
            "seasons": [ { "seasonNumber": 0, "monitored": false },
                         { "seasonNumber": 1, "monitored": true,
                           "statistics": { "episodeFileCount": 1, "episodeCount": 2, "totalEpisodeCount": 3, "sizeOnDisk": 500 } } ],
            "images": []
        });
        let s: Series = serde_json::from_value(v.clone()).unwrap();
        let ep = |id: i64, air: &str, has_file: bool| -> Episode {
            serde_json::from_value(serde_json::json!({ "id": id, "seriesId": 3, "seasonNumber": 1, "episodeNumber": id,
                "airDateUtc": air, "monitored": true, "hasFile": has_file, "episodeFileId": if has_file { 9 } else { 0 } }))
            .unwrap()
        };
        let episodes = [
            ep(1, "2019-01-01T00:00:00Z", true),
            ep(2, "2019-01-08T00:00:00Z", false),
            ep(3, "2999-01-01T00:00:00Z", false),
        ];
        let (rec, files) = series(&s, &episodes, &[], 1_700_000_000);
        assert_eq!((rec.file_count, rec.wanted_count, rec.size_on_disk), (0, 2, 0));
        assert_eq!(rec.rating, Some(8.4));
        assert_eq!(rec.released_at, Some(1_546_300_800));
        assert_eq!(rec.detail.studio.as_deref(), Some("HBO"));
        assert_eq!(
            rec.detail.seasons[1],
            SeasonInfo {
                number: 1,
                monitored: true,
                episode_count: 2,
                file_count: 1,
                total_episode_count: 3,
                size_on_disk: 500
            }
        );
        assert!(files.is_empty());

        let mut with_stats = v;
        with_stats["statistics"] = serde_json::json!({ "episodeFileCount": 1, "episodeCount": 2, "sizeOnDisk": 500 });
        let s: Series = serde_json::from_value(with_stats).unwrap();
        let (rec, _) = series(&s, &[], &[], 1_700_000_000);
        assert_eq!((rec.file_count, rec.wanted_count, rec.size_on_disk), (1, 2, 500));
    }
}
