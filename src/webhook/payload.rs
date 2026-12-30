//! Reading a webhook call (docs/specs/arr-webhook.md §4–5): the event type and the ids the worker
//! reads again. Nothing else in the payload is used; what changed is read from the *arr's API.

use serde_json::Value;

use crate::hunt::Hint;

/// Ids above this are not ids (JSON numbers stay exact up to 2^53).
const MAX_ID: i64 = 1 << 53;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    /// `eventType`, cut to 64 characters of `[A-Za-z]`; `unknown` when absent.
    pub event_type: String,
    pub hint: Hint,
    pub test: bool,
    /// predatarr has no use for this call.
    pub ignored: bool,
}

fn id(v: &Value) -> Option<i64> {
    v.get("id")?.as_i64().filter(|i| (1..=MAX_ID).contains(i))
}

/// A call names at most one movie or series (`movie.id`, `series.id`; `artist.id` and `author.id`
/// for music and books); episodes, albums and books are read through it or the history.
pub fn parse(body: &[u8]) -> Received {
    let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let event_type: String = value
        .get("eventType")
        .and_then(Value::as_str)
        .map(|t| t.chars().filter(char::is_ascii_alphabetic).take(64).collect())
        .filter(|t: &String| !t.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());
    let movie = value.get("movie").and_then(id);
    let series = ["series", "artist", "author"].iter().find_map(|k| value.get(*k).and_then(id));
    let mut hint = Hint::default();
    let mut test = false;
    match event_type.as_str() {
        "Test" => test = true,
        "Grab" | "DownloadFailure" => {
            hint.track = true;
            hint.queue = true;
        }
        "Download" | "ImportComplete" | "Rename" | "Retag" | "MovieFileDelete" | "EpisodeFileDelete"
        | "BookFileDelete" => hint.track = true,
        "MovieAdded" | "MovieDelete" => hint.movies.extend(movie),
        "SeriesAdd" | "SeriesDelete" | "ArtistAdd" | "ArtistDelete" | "AlbumDelete" | "AuthorAdded" | "BookAdded"
        | "AuthorDelete" | "BookDelete" => hint.series.extend(series),
        "ManualInteractionRequired" => hint.queue = true,
        "Health" | "HealthIssue" | "HealthRestored" => hint.health = true,
        "ApplicationUpdate" => hint.status = true,
        _ => {}
    }
    let ignored = !test && hint == Hint::default();
    Received { event_type, hint, test, ignored }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(v: Value) -> Received {
        parse(v.to_string().as_bytes())
    }

    #[test]
    fn events_become_hints() {
        // Shapes as the probe recorded them (docs/specs/arr-settings-probe/probe-output.txt).
        let grab = of(
            json!({"movie": {"id": 2, "title": "The Godfather"}, "release": {"releaseTitle": "x"}, "eventType": "Grab"}),
        );
        assert!(grab.hint.track && grab.hint.queue && !grab.ignored);
        let added = of(json!({"movie": {"id": 1, "tmdbId": 603}, "addMethod": "manual", "eventType": "MovieAdded"}));
        assert_eq!(added.hint.movies.iter().copied().collect::<Vec<_>>(), [1]);
        assert!(!added.hint.track);
        let series = of(json!({"series": {"id": 1, "tvdbId": 81189}, "eventType": "SeriesAdd"}));
        assert_eq!(series.hint.series.iter().copied().collect::<Vec<_>>(), [1]);
        let album = of(json!({"artist": {"id": 4}, "album": {"id": 9}, "eventType": "AlbumDelete"}));
        assert_eq!(album.hint.series.iter().copied().collect::<Vec<_>>(), [4]);
        let author = of(json!({"author": {"id": 5, "name": "x"}, "eventType": "AuthorAdded"}));
        assert_eq!(author.hint.series.iter().copied().collect::<Vec<_>>(), [5]);
        let failed = of(json!({"eventType": "DownloadFailure"}));
        assert!(failed.hint.track && failed.hint.queue);
        let dl =
            of(json!({"series": {"id": 1}, "episodes": [{"id": 21}], "isUpgrade": false, "eventType": "Download"}));
        assert!(dl.hint.track && dl.hint.series.is_empty(), "an import is read through the history");
        assert!(of(json!({"eventType": "ManualInteractionRequired"})).hint.queue);
        assert!(of(json!({"eventType": "HealthRestored"})).hint.health);
        assert!(of(json!({"eventType": "ApplicationUpdate"})).hint.status);
    }

    #[test]
    fn tests_unknown_events_and_garbage_are_harmless() {
        let t = of(json!({"movie": {"id": 1, "title": "Test Title"}, "eventType": "Test"}));
        assert!(t.test && !t.ignored && t.hint == Hint::default(), "a test's made-up ids are not read");
        let unknown = of(json!({"eventType": "Something<script>New"}));
        assert_eq!(unknown.event_type, "SomethingscriptNew");
        assert!(unknown.ignored);
        let garbage = parse(b"\x00not json");
        assert_eq!(garbage.event_type, "unknown");
        assert!(garbage.ignored);
        for bad in [json!(0), json!(-4), json!(1_i64 << 54), json!("7"), json!(1.5)] {
            assert!(of(json!({"movie": {"id": bad}, "eventType": "MovieAdded"})).ignored, "{bad}");
        }
        let long = "A".repeat(500);
        assert_eq!(of(json!({ "eventType": long })).event_type.len(), 64);
    }
}
