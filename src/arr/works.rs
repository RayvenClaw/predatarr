//! Artists with albums (Lidarr) and authors with books (Readarr, Chaptarr), read into the shapes the
//! rest of predatarr knows from Sonarr: a title with parts, and one file per part
//! (docs/specs/more-apps.md §4).
//!
//! An album has a file once every track of it is there: until then the app itself lists it as
//! missing and takes any release of it. What an album's tracks or a book's files say is put together
//! to the one file: the sizes added up, the worst quality, the lowest score.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::ArrKind;
use super::models::{Episode, MediaFile, Series};

/// How one app names its titles, their parts and the files.
#[derive(Debug, Clone, Copy)]
pub struct Names {
    /// `GET`: every title, or one with its id behind it.
    pub titles: &'static str,
    /// `GET` with [`Self::title_id`]: the title's parts.
    pub parts: &'static str,
    /// `GET` with [`Self::title_id`]: the title's files.
    pub files: &'static str,
    pub title_id: &'static str,
    pub part_id: &'static str,
    title: &'static str,
    /// The part's count of files, and of the files it should have.
    file_count: &'static str,
    total_count: Option<&'static str>,
}

const ALBUMS: Names = Names {
    titles: "/api/v3/artist",
    parts: "/api/v3/album",
    files: "/api/v3/trackfile",
    title_id: "artistId",
    part_id: "albumId",
    title: "artistName",
    file_count: "trackFileCount",
    total_count: Some("totalTrackCount"),
};

const BOOKS: Names = Names {
    titles: "/api/v3/author",
    parts: "/api/v3/book",
    files: "/api/v3/bookfile",
    title_id: "authorId",
    part_id: "bookId",
    title: "authorName",
    file_count: "bookFileCount",
    // An audiobook may be one file or fifty; the app does not know how many there should be.
    total_count: None,
};

impl Names {
    /// `None` for an app whose files are videos.
    pub fn of(kind: ArrKind) -> Option<Self> {
        match kind {
            ArrKind::Lidarr => Some(ALBUMS),
            ArrKind::Readarr | ArrKind::Chaptarr => Some(BOOKS),
            ArrKind::Radarr | ArrKind::Sonarr | ArrKind::Whisparr | ArrKind::WhisparrV3 => None,
        }
    }
}

fn take(o: &mut Map<String, Value>, from: &str, to: &str) {
    if let Some(v) = o.remove(from) {
        o.insert(to.to_owned(), v);
    }
}

/// Read an artist or author; `None` when it is not one.
pub fn title(kind: ArrKind, raw: Value) -> Option<Series> {
    let names = Names::of(kind)?;
    let Value::Object(mut o) = raw else { return None };
    let profiles = ["ebook", "audiobook"]
        .into_iter()
        .filter_map(|m| {
            let id = o.get(&format!("{m}QualityProfileId"))?.as_i64().filter(|&p| p > 0)?;
            Some((m.to_owned(), id))
        })
        .collect();
    take(&mut o, names.title, "title");
    take(&mut o, "sortName", "sortTitle");
    // Lidarr's own pages are addressed by the MusicBrainz id.
    if kind == ArrKind::Lidarr {
        take(&mut o, "foreignArtistId", "titleSlug");
    }
    // Chaptarr leaves the profile empty where it has one per format.
    for key in ["qualityProfileId", "tags", "images", "monitored"] {
        if o.get(key).is_some_and(Value::is_null) {
            o.remove(key);
        }
    }
    if let Some(Value::Object(r)) = o.get_mut("ratings") {
        r.insert("source".into(), json!(kind.as_str()));
    }
    // They count tracks, or books of every kind: the parts are counted once they are read.
    o.remove("statistics");
    let mut series: Series = serde_json::from_value(Value::Object(o)).ok()?;
    series.format_profiles = profiles;
    series.valid().then_some(series)
}

/// Read an album or book of `title`; `None` when it is not one.
pub fn part(kind: ArrKind, title: &Series, raw: Value) -> Option<Episode> {
    let names = Names::of(kind)?;
    let Value::Object(mut o) = raw else { return None };
    let count = |name: &str| o.get("statistics").and_then(|s| s.get(name)).and_then(Value::as_i64).unwrap_or(0);
    let files = count(names.file_count);
    let has_file = files > 0 && names.total_count.is_none_or(|total| files >= count(total));
    let media_type = o.get("mediaType").and_then(Value::as_str).map(str::to_ascii_lowercase);
    if let Some(Value::String(t)) = o.get_mut("title")
        && media_type.as_deref() == Some("audiobook")
    {
        // Chaptarr lists a book once per format, under the same title.
        t.push_str(" (audiobook)");
    }
    let mut kept = Map::new();
    for (from, to) in [
        ("id", "id"),
        (names.title_id, "seriesId"),
        ("title", "title"),
        ("releaseDate", "airDateUtc"),
        ("monitored", "monitored"),
    ] {
        if let Some(v) = o.remove(from).filter(|v| !v.is_null()) {
            kept.insert(to.to_owned(), v);
        }
    }
    kept.insert("hasFile".into(), json!(has_file));
    let mut episode: Episode = serde_json::from_value(Value::Object(kept)).ok()?;
    // Chaptarr has a quality profile for ebooks and one for audiobooks.
    episode.quality_profile_id = media_type.and_then(|m| title.format_profiles.get(&m).copied());
    episode.valid().then_some(episode)
}

/// The one file each part has, from the files the app lists for the whole title: by the part's id.
pub fn files(kind: ArrKind, title_path: Option<&str>, raw: Vec<Value>) -> HashMap<i64, MediaFile> {
    let Some(names) = Names::of(kind) else { return HashMap::new() };
    let mut of_part: HashMap<i64, Vec<(i64, MediaFile)>> = HashMap::new();
    for v in raw {
        let Some(part) = v.get(names.part_id).and_then(Value::as_i64).filter(|&p| p > 0) else { continue };
        let weight = v.get("qualityWeight").and_then(Value::as_i64).unwrap_or(0);
        let Ok(file) = serde_json::from_value::<MediaFile>(v) else { continue };
        if file.valid() {
            of_part.entry(part).or_default().push((weight, file));
        }
    }
    of_part.into_iter().filter_map(|(part, files)| Some((part, put_together(title_path, files)?))).collect()
}

fn put_together(title_path: Option<&str>, mut files: Vec<(i64, MediaFile)>) -> Option<MediaFile> {
    files.sort_by_key(|(weight, f)| (*weight, f.id));
    let size = crate::media::sum_sizes(files.iter().map(|(_, f)| f.size));
    // The app gives every new file a higher id, so a replaced track shows.
    let id = files.iter().map(|(_, f)| f.id).max()?;
    let cutoff = files.iter().filter_map(|(_, f)| f.quality_cutoff_not_met).reduce(|a, b| a || b);
    let score = files.iter().filter_map(|(_, f)| f.custom_format_score).min();
    let added = files.iter().filter_map(|(_, f)| f.date_added.clone()).max();
    let mut path = files[0].1.path.clone().unwrap_or_default();
    for (_, f) in &files[1..] {
        path = common_folder(&path, f.path.as_deref().unwrap_or_default());
    }
    let same = |get: fn(&MediaFile) -> &Option<String>| {
        let first = get(&files[0].1).clone();
        first.filter(|n| files.iter().all(|(_, f)| get(f).as_ref() == Some(n)))
    };
    let (scene_name, release_group) = (same(|f| &f.scene_name), same(|f| &f.release_group));
    // The worst one stands for all.
    let (_, worst) = files.swap_remove(0);
    let relative = title_path.and_then(|t| path.strip_prefix(t.trim_end_matches(['/', '\\']))).unwrap_or(&path);
    Some(MediaFile {
        id,
        relative_path: relative.trim_matches(['/', '\\']).to_owned(),
        size,
        languages: Vec::new(),
        custom_format_score: score,
        quality_cutoff_not_met: cutoff,
        scene_name,
        release_group,
        path: Some(path),
        date_added: added,
        ..worst
    })
}

/// The folder both paths are in.
fn common_folder(a: &str, b: &str) -> String {
    let same = a.char_indices().zip(b.chars()).take_while(|((_, x), y)| x == y).map(|((i, x), _)| i + x.len_utf8());
    let shared = &a[..same.last().unwrap_or(0)];
    let folder = shared.len() == a.len() && b[shared.len()..].starts_with(['/', '\\']);
    if folder { shared.to_owned() } else { shared.rfind(['/', '\\']).map_or("", |at| &shared[..at]).to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_album_has_a_file_once_every_track_is_there() {
        let artist = title(ArrKind::Lidarr, json!({ "id": 3, "artistName": "Ada" })).unwrap();
        let album = |have: i64, total: i64| {
            part(
                ArrKind::Lidarr,
                &artist,
                json!({
                    "id": 7, "artistId": 3, "title": "Blue Hours", "monitored": true,
                    "releaseDate": "2019-05-03T00:00:00Z",
                    "statistics": { "trackFileCount": have, "trackCount": total, "totalTrackCount": total }
                }),
            )
            .unwrap()
        };
        assert!(album(12, 12).has_file);
        assert!(!album(11, 12).has_file && !album(0, 0).has_file);
        let a = album(12, 12);
        assert_eq!((a.series_id, a.title.as_deref()), (3, Some("Blue Hours")));
        assert_eq!(a.air_date_utc.as_deref(), Some("2019-05-03T00:00:00Z"));
    }

    #[test]
    fn a_book_of_each_format_has_its_own_profile_and_name() {
        let author = title(
            ArrKind::Chaptarr,
            json!({
                "id": 2, "authorName": "Ida Quill", "sortName": "quill, ida", "monitored": true,
                "qualityProfileId": null, "ebookQualityProfileId": 4, "audiobookQualityProfileId": 5,
                "ratings": { "value": 8.1, "votes": 3 }, "statistics": { "sizeOnDisk": 1 }
            }),
        )
        .unwrap();
        let book = |media: &str| {
            part(
                ArrKind::Chaptarr,
                &author,
                json!({
                    "id": 9, "authorId": 2, "title": "The Reef", "mediaType": media, "monitored": true,
                    "releaseDate": null, "statistics": { "bookFileCount": 30 }
                }),
            )
            .unwrap()
        };
        assert_eq!(author.title, "Ida Quill");
        assert_eq!([book("ebook"), book("audiobook")].map(|b| b.quality_profile_id), [Some(4), Some(5)]);
        assert_eq!(book("audiobook").title.as_deref(), Some("The Reef (audiobook)"));
        assert!(book("ebook").has_file);
    }

    #[test]
    fn the_files_of_an_album_are_put_together() {
        let file = |id: i64, name: &str, quality: &str, weight: i64, cutoff: bool, score: i64| {
            json!({
                "id": id, "artistId": 3, "albumId": 7, "path": format!("/music/Ada/Blue Hours (2019)/{name}"),
                "size": 1000, "dateAdded": "2024-01-01T00:00:00Z", "sceneName": "Ada-Blue_Hours-2019-GRP",
                "quality": { "quality": { "id": 1, "name": quality }, "revision": { "version": 1, "real": 0 } },
                "qualityWeight": weight, "qualityCutoffNotMet": cutoff, "customFormatScore": score
            })
        };
        let raw = vec![
            file(20, "01 Dawn.flac", "FLAC", 21, false, 10),
            file(24, "02 Dusk.mp3", "MP3-320", 14, true, 0),
            file(21, "03 Noon.flac", "FLAC", 21, false, 10),
        ];
        let all = files(ArrKind::Lidarr, Some("/music/Ada"), raw);
        let f = &all[&7];
        assert_eq!((f.id, f.size, f.quality.quality.name.as_str()), (24, 3000, "MP3-320"));
        assert_eq!((f.quality_cutoff_not_met, f.custom_format_score), (Some(true), Some(0)));
        assert_eq!(f.relative_path, "Blue Hours (2019)");
        assert_eq!(f.scene_name.as_deref(), Some("Ada-Blue_Hours-2019-GRP"));
        assert_eq!(common_folder("/m/a/1.mp3", "/m/ab/1.mp3"), "/m");
        assert_eq!(common_folder("/m/a", "/m/a/2.mp3"), "/m/a");
        assert_eq!(common_folder("", "/m"), "");
    }
}
