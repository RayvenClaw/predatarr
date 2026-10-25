//! The release filter's parser and custom-format engine against what the real Radarr 6.4.4 and
//! Sonarr 4.0.20 said about the same titles (docs/specs/release-filter.md §11). Recorded by
//! `docs/specs/release-filter-probe/probe.sh` into `tests/fixtures/filter-corpus.json`.
//!
//! predatarr may answer "unknown" anywhere; wherever it answers for sure, it must agree.

use predatarr::arr::ArrKind;
use predatarr::arr::models::CustomFormat;
use predatarr::filter::formats::{Formats, Release};
use predatarr::filter::quality;
use predatarr::rules::Tri;
use serde_json::Value;

fn corpus() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/filter-corpus.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("corpus present")).expect("corpus is JSON")
}

struct Tally {
    titles: usize,
    quality_known: usize,
    group_known: usize,
    format_answers: usize,
    format_known: usize,
}

fn check(app: &str, kind: ArrKind, data: &Value) -> (Vec<String>, Tally) {
    let formats: Vec<CustomFormat> = serde_json::from_value(data["custom_formats"].clone()).unwrap();
    let engine = Formats::build(kind, &formats);
    assert!(engine.broken.is_empty(), "{app}: formats that did not compile: {:?}", engine.broken);
    let mut wrong = Vec::new();
    let mut t = Tally { titles: 0, quality_known: 0, group_known: 0, format_answers: 0, format_known: 0 };
    for entry in data["titles"].as_array().unwrap() {
        let title = entry["title"].as_str().unwrap();
        t.titles += 1;
        let parsed = quality::parse(title, kind);
        let arr_quality = entry["quality"]["name"].as_str().unwrap_or("?");
        if let Some(q) = parsed.quality {
            t.quality_known += 1;
            if q.name(kind) != arr_quality {
                wrong.push(format!("{app} quality {title:?}: ours {} *arr {arr_quality}", q.name(kind)));
            }
            let arr_source = entry["quality"]["source"].as_str().unwrap_or("?");
            let arr_res = entry["quality"]["resolution"].as_i64().unwrap_or(-1);
            if i64::from(q.resolution) != arr_res {
                wrong.push(format!("{app} resolution {title:?}: ours {} *arr {arr_res} ({arr_source})", q.resolution));
            }
        }
        // Missing a revision would let the upgrade rule drop a proper; seeing one too many is safe.
        if entry["revision"]["version"].as_i64().unwrap_or(1) > 1 && !parsed.revised {
            wrong.push(format!("{app} revision {title:?}: the *arr sees one, we do not"));
        }
        if let Some(g) = &parsed.group {
            t.group_known += 1;
            if Some(g.as_str()) != entry["group"].as_str() {
                wrong.push(format!("{app} group {title:?}: ours {g} *arr {:?}", entry["group"]));
            }
        }
        let matched: Vec<i64> = entry["formats"].as_array().unwrap().iter().filter_map(Value::as_i64).collect();
        for &(id, tri) in engine.evaluate(&Release { title, size: 0, parsed: &parsed }).iter() {
            t.format_answers += 1;
            let arr = matched.contains(&id);
            let name = formats.iter().find(|f| f.id == id).map_or("?", |f| f.name.as_str());
            match tri {
                Tri::Unknown => {}
                Tri::Pass if arr => t.format_known += 1,
                Tri::Fail if !arr => t.format_known += 1,
                _ => wrong.push(format!("{app} format {name:?} on {title:?}: ours {tri:?}, *arr matched {arr}")),
            }
        }
    }
    (wrong, t)
}

#[test]
fn agrees_with_the_arr_wherever_it_is_sure() {
    let c = corpus();
    let mut wrong = Vec::new();
    for (app, kind) in [("radarr", ArrKind::Radarr), ("sonarr", ArrKind::Sonarr)] {
        let (w, t) = check(app, kind, &c[app]);
        wrong.extend(w);
        eprintln!(
            "{app}: {} titles, quality known {} , group known {}, formats known {} of {}",
            t.titles, t.quality_known, t.group_known, t.format_known, t.format_answers
        );
        // The parser must stay useful, not only safe: most plain scene names are recognised.
        assert!(t.quality_known * 2 > t.titles, "{app}: only {} of {} qualities known", t.quality_known, t.titles);
        assert!(
            t.format_known * 3 > t.format_answers * 2,
            "{app}: only {} of {} format answers known",
            t.format_known,
            t.format_answers
        );
    }
    assert!(wrong.is_empty(), "{} disagreements:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn quality_names_exist_in_the_arr() {
    let c = corpus();
    for (app, kind) in [("radarr", ArrKind::Radarr), ("sonarr", ArrKind::Sonarr)] {
        let defs: Vec<(String, i64)> = c[app]["qualities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| (q["name"].as_str().unwrap().to_owned(), q["resolution"].as_i64().unwrap()))
            .collect();
        for title in c[app]["titles"].as_array().unwrap().iter().map(|e| e["title"].as_str().unwrap()) {
            if let Some(q) = quality::parse(title, kind).quality {
                assert!(
                    defs.iter().any(|(n, r)| n == q.name(kind) && *r == i64::from(q.resolution)),
                    "{app}: {} is not one of its qualities",
                    q.name(kind)
                );
            }
        }
    }
}
