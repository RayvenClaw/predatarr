//! The release filter's parser and custom-format engine against what the real Radarr 7.0.3 and
//! Sonarr 4.0.20 said about the same titles (docs/specs/release-filter.md §11). Recorded by
//! `docs/specs/release-filter-probe/probe.sh` into `tests/fixtures/filter-corpus.json`.
//!
//! predatarr may answer "unknown" anywhere; wherever it answers for sure, it must agree.

use predatarr::arr::ArrKind;
use predatarr::arr::models::CustomFormat;
use predatarr::filter::facts::{self, Facts, Source};
use predatarr::filter::formats::{Formats, Release};
use predatarr::filter::language::{self, Lang, MediaFacts};
use predatarr::filter::quality;
use predatarr::indexers::xml;
use predatarr::rules::Tri;
use serde_json::Value;

fn corpus() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/filter-corpus.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("corpus present")).expect("corpus is JSON")
}

#[derive(Default)]
struct Tally {
    titles: usize,
    quality_known: usize,
    group_known: usize,
    format_answers: usize,
    format_known: usize,
    /// Titles the *arr matched to a library item, and those whose languages predatarr knew.
    with_media: usize,
    languages_known: usize,
}

fn media(kind: ArrKind, entry: &Value) -> Option<MediaFacts> {
    let m = entry.get("media").filter(|m| !m.is_null())?;
    let original = m["original_language"]
        .as_str()
        .map(|n| if n == language::UNKNOWN { Some(language::UNKNOWN) } else { language::by_name(kind, n) });
    Some(MediaFacts {
        title: m["title"].as_str()?.to_owned(),
        year: m["year"].as_i64().and_then(|y| i32::try_from(y).ok()),
        original: original.flatten(),
    })
}

fn names(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

fn same_set(ours: &[Lang], arr: &[String]) -> bool {
    ours.len() == arr.len() && ours.iter().all(|l| arr.iter().any(|a| a == l))
}

/// What the feed brings: its attributes, whether the *arr reads it as Torznab, the indexer's
/// multi-language setting.
struct Feed<'a> {
    attrs: &'a [(String, String)],
    torrent: bool,
    multi: &'a [Lang],
}

const PARSE: Feed<'static> = Feed { attrs: &[], torrent: true, multi: &[] };

/// The facts of a corpus entry, as the proxy would gather them with the *arr's library item.
fn gather(
    kind: ArrKind,
    title: &str,
    parsed: &quality::Parsed,
    feed: &Feed<'_>,
    media: Option<&MediaFacts>,
    episode_titles: &[String],
) -> Facts {
    let numbers = facts::episodes(title).map(|e| e.numbers).unwrap_or_default();
    // The probe recorded the matched episodes' titles in the order of their numbers.
    let lookup =
        |_: u32, e: u32| numbers.iter().position(|n| *n == e).and_then(|i| episode_titles.get(i)).map(String::as_str);
    let lookup: &facts::EpisodeTitle<'_> = &lookup;
    facts::gather(
        &Source {
            kind,
            title,
            parsed,
            attrs: feed.attrs,
            torrent: feed.torrent,
            media,
            episode_title: media.map(|_| lookup),
            multi: Some(feed.multi),
        },
        facts::Needs::ALL,
    )
}

fn compare_formats(
    app: &str,
    formats: &[CustomFormat],
    engine: &Formats,
    release: &Release<'_>,
    matched: &[i64],
    wrong: &mut Vec<String>,
    t: &mut Tally,
) {
    for &(id, tri) in engine.evaluate(release).iter() {
        t.format_answers += 1;
        let arr = matched.contains(&id);
        let name = formats.iter().find(|f| f.id == id).map_or("?", |f| f.name.as_str());
        match tri {
            Tri::Unknown => {}
            Tri::Pass if arr => t.format_known += 1,
            Tri::Fail if !arr => t.format_known += 1,
            _ => wrong.push(format!("{app} format {name:?} on {:?}: ours {tri:?}, *arr matched {arr}", release.title)),
        }
    }
}

fn check(app: &str, kind: ArrKind, data: &Value) -> (Vec<String>, Tally) {
    let formats: Vec<CustomFormat> = serde_json::from_value(data["custom_formats"].clone()).unwrap();
    let engine = Formats::build(kind, &formats);
    assert!(engine.broken.is_empty(), "{app}: formats that did not compile: {:?}", engine.broken);
    assert!(engine.unsupported.is_empty(), "{app}: conditions never judged: {:?}", engine.unsupported);
    let mut wrong = Vec::new();
    let mut t = Tally::default();
    for entry in data["titles"].as_array().unwrap() {
        let title = entry["title"].as_str().unwrap();
        t.titles += 1;
        // A title the *arr cannot parse at all (no episode number, say) is rejected by it whatever
        // we make of it: there is nothing to compare.
        if entry["quality"].is_null() {
            continue;
        }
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
        // Radarr parses languages and editions from its simple title: ours must be the same.
        if kind == ArrKind::Radarr
            && let Some(ours) = predatarr::filter::formats::simple_title(title)
            && Some(ours.as_str()) != entry["simple"].as_str()
        {
            wrong.push(format!("{app} simple title {title:?}: ours {ours:?} *arr {:?}", entry["simple"]));
        }
        let m = media(kind, entry);
        let episodes = names(&entry["media"]["episodes"]);
        let f = gather(kind, title, &parsed, &PARSE, m.as_ref(), &episodes);
        if m.is_some() {
            t.with_media += 1;
        }
        let arr_langs = names(&entry["languages"]);
        if let Some(ours) = &f.languages {
            t.languages_known += usize::from(m.is_some());
            if !same_set(ours, &arr_langs) {
                wrong.push(format!("{app} languages {title:?}: ours {ours:?} *arr {arr_langs:?}"));
            }
        }
        if let Some(e) = &f.edition
            && Some(e.as_str()) != entry["edition"].as_str().or(Some(""))
        {
            wrong.push(format!("{app} edition {title:?}: ours {e:?} *arr {:?}", entry["edition"]));
        }
        if let Some(y) = f.year {
            // The parse answer has the title's year; the movie's year only counts with a movie.
            let arr = entry["year"].as_i64().filter(|y| *y > 0).or_else(|| entry["media"]["year"].as_i64());
            if arr != Some(i64::from(y)) {
                wrong.push(format!("{app} year {title:?}: ours {y} *arr {arr:?}"));
            }
        }
        if let Some(rt) = f.release_type {
            let arr = match entry["release_type"].as_str() {
                Some("singleEpisode") => 1,
                Some("multiEpisode") => 2,
                Some("seasonPack") => 3,
                _ => 0,
            };
            if rt != arr {
                wrong.push(format!("{app} release type {title:?}: ours {rt} *arr {arr}"));
            }
        }
        let matched: Vec<i64> = entry["formats"].as_array().unwrap().iter().filter_map(Value::as_i64).collect();
        let release = Release { title, size: 0, parsed: &parsed, facts: &f };
        compare_formats(app, &formats, &engine, &release, &matched, &mut wrong, &mut t);
    }
    (wrong, t)
}

/// The interactive-search releases of the attribute probe: languages and flags from the feed.
fn check_attributes(app: &str, kind: ArrKind, c: &Value) -> Vec<String> {
    let data = &c[app];
    let formats: Vec<CustomFormat> = serde_json::from_value(data["custom_formats"].clone()).unwrap();
    let engine = Formats::build(kind, &formats);
    let flag_bits: Vec<(String, u32)> = data["enums"]["IndexerFlagSpecification"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.replace(' ', "_"), v.as_u64().unwrap() as u32))
        .collect();
    // The searched item: The Matrix / Breaking Bad S01E01, as the corpus titles recorded it.
    let lib = data["titles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| matches!(e["media"]["title"].as_str(), Some("The Matrix" | "Breaking Bad")))
        .expect("the searched item is in the corpus");
    let m = media(kind, lib).unwrap();
    let episodes = names(&lib["media"]["episodes"]);
    let mut wrong = Vec::new();
    let mut seen = 0;
    for row in c["attributes"][app].as_array().unwrap() {
        let attrs: Vec<(String, String)> = row["attrs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p[0].as_str().unwrap().to_owned(), p[1].as_str().unwrap().to_owned()))
            .collect();
        // Only what reaches the *arr through the proxy: no dropped attributes, no elements.
        if !row["elements"].as_array().unwrap().is_empty() || attrs.iter().any(|(k, _)| !xml::kept_attr(k)) {
            continue;
        }
        seen += 1;
        let title = row["title"].as_str().unwrap();
        let indexer = row["indexer"].as_str().unwrap();
        let multi: &[Lang] = if indexer == "torznab_multi_german" { &["German"] } else { &[] };
        let parsed = quality::parse(title, kind);
        let feed = Feed { attrs: &attrs, torrent: indexer != "newznab", multi };
        let f = gather(kind, title, &parsed, &feed, Some(&m), &episodes);
        let arr_langs = names(&row["languages"]);
        match &f.languages {
            Some(ours) if !same_set(ours, &arr_langs) => {
                wrong.push(format!("{app} {indexer} {}: languages ours {ours:?} *arr {arr_langs:?}", row["case"]));
            }
            Some(_) => {}
            None => wrong.push(format!("{app} {indexer} {}: languages unknown", row["case"])),
        }
        let arr_flags = match &row["flags"] {
            Value::Number(n) => n.as_u64().unwrap() as u32,
            Value::Array(a) => a
                .iter()
                .map(|n| {
                    let n = n.as_str().unwrap().to_lowercase();
                    flag_bits.iter().find(|(k, _)| *k == n).map(|(_, b)| *b).unwrap_or(u32::MAX)
                })
                .fold(0, |acc, b| acc | b),
            _ => u32::MAX,
        };
        if f.flags != Some(arr_flags) {
            wrong.push(format!("{app} {indexer} {}: flags ours {:?} *arr {arr_flags}", row["case"], f.flags));
        }
        let matched: Vec<i64> = row["formats"].as_array().unwrap().iter().filter_map(Value::as_i64).collect();
        let release = Release { title, size: 0, parsed: &parsed, facts: &f };
        compare_formats(app, &formats, &engine, &release, &matched, &mut wrong, &mut Tally::default());
    }
    assert!(seen >= 30, "{app}: only {seen} attribute cases");
    wrong
}

#[test]
fn agrees_with_the_arr_wherever_it_is_sure() {
    let c = corpus();
    let mut wrong = Vec::new();
    let mut tallies = Vec::new();
    for (app, kind) in [("radarr", ArrKind::Radarr), ("sonarr", ArrKind::Sonarr)] {
        let (w, t) = check(app, kind, &c[app]);
        wrong.extend(w);
        wrong.extend(check_attributes(app, kind, &c));
        tallies.push((app, t));
    }
    assert!(wrong.is_empty(), "{} disagreements:\n{}", wrong.len(), wrong.join("\n"));
    for (app, t) in tallies {
        eprintln!(
            "{app}: {} titles, quality known {}, group known {}, formats known {} of {}, languages known {} of {} with an item",
            t.titles, t.quality_known, t.group_known, t.format_known, t.format_answers, t.languages_known, t.with_media
        );
        // The parser must stay useful, not only safe: most plain scene names are recognised.
        assert!(t.quality_known * 2 > t.titles, "{app}: only {} of {} qualities known", t.quality_known, t.titles);
        assert!(
            t.format_known * 3 > t.format_answers * 2,
            "{app}: only {} of {} format answers known",
            t.format_known,
            t.format_answers
        );
        assert!(
            t.languages_known * 4 > t.with_media * 3,
            "{app}: languages known for only {} of {} titles with an item",
            t.languages_known,
            t.with_media
        );
    }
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

#[test]
fn language_ids_match_the_arr() {
    let c = corpus();
    for (app, kind) in [("radarr", ArrKind::Radarr), ("sonarr", ArrKind::Sonarr)] {
        for (name, id) in c[app]["enums"]["LanguageSpecification"].as_object().unwrap() {
            let ours = language::by_id(kind, id.as_i64().unwrap()).map(str::to_lowercase);
            assert_eq!(ours.as_deref(), Some(name.as_str()), "{app}: language id {id}");
        }
    }
}

/// Release titles come from indexers in any script, and a panic takes the whole process down
/// (`panic = "abort"`), so every Radarr and Sonarr search fails until it restarts. Every fourth corpus
/// title with a multi-byte character at each position goes through what the proxy runs per release.
#[test]
fn no_title_can_crash_the_parser() {
    let c = corpus();
    for (app, kind) in [("radarr", ArrKind::Radarr), ("sonarr", ArrKind::Sonarr)] {
        let formats: Vec<CustomFormat> = serde_json::from_value(c[app]["custom_formats"].clone()).unwrap();
        let engine = Formats::build(kind, &formats);
        let base: Vec<&str> =
            c[app]["titles"].as_array().unwrap().iter().step_by(4).filter_map(|e| e["title"].as_str()).collect();
        let m = MediaFacts {
            title: "Show 2019".to_owned(),
            year: Some(2019),
            original: language::by_name(kind, "English"),
        };
        let episodes = vec!["Pilot".to_owned(); 4];
        let mut n = 0usize;
        for title in base {
            for (i, (at, _)) in title.char_indices().chain([(title.len(), ' ')]).enumerate() {
                let wide = ["é", "ト", "😀", "』"][i % 4];
                let t = format!("{}{wide}{}", &title[..at], &title[at..]);
                let parsed = quality::parse(&t, kind);
                let f = gather(kind, &t, &parsed, &PARSE, Some(&m), &episodes);
                engine.evaluate(&Release { title: &t, size: 0, parsed: &parsed, facts: &f });
                n += 1;
            }
        }
        assert!(n > 10_000, "{app}: only {n} titles tried");
    }
}
