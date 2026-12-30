//! Sizes and release profiles against what every supported version of Radarr and Sonarr answered
//! (docs/specs/release-filter.md §4.4, §4.5, §13 P19, P20). Recorded by
//! `docs/specs/release-filter-probe/limits/probe.sh` into `tests/fixtures/filter-limits.json`.
//!
//! predatarr may answer "unknown" anywhere; wherever it answers for sure, it must agree.

use predatarr::arr::MainKind;
use predatarr::arr::models::{ArrLimits, ReleaseProfile, SizeLimit};
use predatarr::filter::facts::episodes_since;
use predatarr::filter::limits::{Length, Limits, Named, Runtimes, names_a_special};
use predatarr::filter::{quality, version};
use serde_json::{Value, json};

/// What the versions that agree answered, with the newest and the oldest of them.
fn recorded() -> Vec<(MainKind, Vec<String>, Value)> {
    let path = format!("{}/tests/fixtures/filter-limits.json", env!("CARGO_MANIFEST_DIR"));
    let all: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("recording present")).unwrap();
    [("radarr", MainKind::Radarr), ("sonarr", MainKind::Sonarr)]
        .into_iter()
        .flat_map(|(app, kind)| {
            all[app].as_array().unwrap().iter().map(move |g| {
                let versions = strings(&g["versions"]);
                (kind, versions, g.clone())
            })
        })
        .collect()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_owned()).collect()
}

fn minutes(v: &Value) -> Option<u32> {
    v.as_u64().filter(|m| *m > 0).map(|m| u32::try_from(m).unwrap())
}

/// The runtimes of the item a release name starts with, as the sync reads them from the *arr's lists.
enum Item {
    Movie(Option<u32>),
    Series(Runtimes),
}

fn item(kind: MainKind, group: &Value, title: &str) -> Item {
    let spaced = title.trim_start_matches("[GRP] ").replace('.', " ");
    let listed = group["listed"].as_array().unwrap();
    let row = listed.iter().find(|r| spaced.starts_with(r[0].as_str().unwrap())).expect("an item of the library");
    if kind == MainKind::Radarr {
        return Item::Movie(minutes(&row[1]));
    }
    let mut runtimes = Runtimes::new(row[2].as_bool().unwrap());
    for e in row[3].as_array().unwrap() {
        let number = |i: usize| u32::try_from(e[i].as_u64().unwrap()).unwrap();
        runtimes.insert(number(0), number(1), minutes(&e[2]).or(minutes(&row[1])));
    }
    Item::Series(runtimes)
}

fn sizes(group: &Value) -> Vec<SizeLimit> {
    let raw: Vec<Value> = group["definitions"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, l)| json!({ "quality": { "name": name }, "minSize": l[0], "maxSize": l[1] }))
        .collect();
    SizeLimit::from_list(&raw)
}

#[test]
fn sizes_match_every_version() {
    let mut wrong = Vec::new();
    for (kind, versions, group) in recorded() {
        let limits = Limits::build(&ArrLimits { sizes: Some(sizes(&group)), ..ArrLimits::default() });
        let (mut asked, mut sure, mut refused) = (0, 0, 0);
        for row in group["sizes"].as_array().unwrap() {
            let title = row["title"].as_str().unwrap();
            let item = item(kind, &group, title);
            for v in [versions.first(), versions.last()].into_iter().flatten() {
                let v = version(v);
                let parsed = quality::parse_since(title, kind, v);
                // The release's quality as the *arr read it, where predatarr does not know it.
                let ours = parsed.quality.map(|q| q.name(kind));
                let read = row["quality"].as_str().unwrap();
                assert!(ours.is_none_or(|q| q == read), "{title:?}: {ours:?}, the *arr {read}");
                let length = match &item {
                    Item::Movie(m) => Length::Movie(*m),
                    Item::Series(r) => Length::Series(r),
                };
                let episodes = (!names_a_special(title)).then(|| episodes_since(title, v)).flatten();
                let size = row["size"].as_u64().unwrap();
                let arr = !row["why"].as_array().unwrap().is_empty();
                asked += 1;
                if let Ok(answer) = limits.size(size, Some(read), Some(length), episodes.as_ref()) {
                    sure += 1;
                    refused += usize::from(answer);
                    // Sonarr refuses what it has no runtime for whatever its size; keeping it is safe.
                    if answer != arr && !row["why"].to_string().contains("Runtime of all episodes is 0") {
                        wrong.push(format!("{kind:?} {v:?} {title:?} of {size}: ours {answer}, *arr {}", row["why"]));
                    }
                }
            }
        }
        println!("{kind:?} {versions:?}: {asked} sizes, {sure} sure, {refused} refused");
        assert!(sure * 2 > asked && refused * 5 > asked, "{kind:?}: {asked} sizes, {sure} sure, {refused} refused");
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_maximum_matches_every_version() {
    for (kind, _, group) in recorded() {
        let limits = Limits::build(&ArrLimits { maximum_size: Some(1500), ..ArrLimits::default() });
        for row in group["maximum"].as_array().unwrap() {
            let arr = row["why"].to_string().contains("too big");
            assert_eq!(limits.size(row["size"].as_u64().unwrap(), None, None, None), Ok(arr), "{kind:?} {row}");
        }
    }
}

#[test]
fn the_words_of_release_profiles_match_every_version() {
    let mut wrong = Vec::new();
    for (kind, versions, group) in recorded() {
        let titles = strings(&group["titles"]);
        let (mut asked, mut unsure) = (0, Vec::new());
        for case in group["terms"].as_array().unwrap() {
            // A term that the *arr refuses to store or fails on: nothing to compare.
            if case.get("refused").is_some() || case.get("error").is_some() {
                continue;
            }
            let mut raw = json!({ "id": 1, "enabled": true });
            raw[case["field"].as_str().unwrap()] = case["stored"].clone();
            let limits = Limits::build(&ArrLimits {
                release_profiles: Some(ReleaseProfile::from_list(&[raw])),
                ..ArrLimits::default()
            });
            for (title, arr) in titles.iter().zip(case["rejected"].as_array().unwrap()) {
                let title = format!("{}{title}", case["item"].as_str().unwrap());
                asked += 1;
                match limits.words(Named { title: &title, tags: None, entries: &[] }) {
                    Ok(ours) if ours != arr.as_bool().unwrap() => {
                        wrong.push(format!("{kind:?} {} {} on {title:?}: ours {ours}", case["field"], case["terms"]));
                    }
                    Ok(_) => {}
                    Err(_) => unsure.push(case["terms"].to_string()),
                }
            }
        }
        let count = unsure.len();
        unsure.dedup();
        println!("{kind:?} {versions:?}: {asked} answers, {count} unsure: {}", unsure.join(" "));
        assert!(count * 4 < asked, "{kind:?}: {count} of {asked} unsure");
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// The probe's item carries tag 1; its first indexer is entry 1, its second entry 2.
#[test]
fn which_releases_a_profile_is_for_matches_every_version() {
    for (kind, _, group) in recorded() {
        let mut seen = 0;
        for row in group["scopes"].as_array().unwrap() {
            let name = row["profile"].as_str().unwrap();
            let tags = match name {
                n if n.starts_with("tag") => json!([1]),
                n if n.starts_with("another") => json!([2]),
                "both tags" => json!([1, 2]),
                _ => json!([]),
            };
            let indexer = if name.contains("second indexer") { 2 } else { 0 };
            let raw =
                json!({ "id": 1, "enabled": name != "off", "required": ["never"], "tags": tags, "indexerId": indexer });
            let limits = Limits::build(&ArrLimits {
                release_profiles: Some(ReleaseProfile::from_list(&[raw])),
                ..ArrLimits::default()
            });
            for (entry, arr) in [1, 2].into_iter().zip(row["rejected"].as_array().unwrap()) {
                let ours = limits.words(Named { title: "Some.Release-GRP", tags: Some(&[1]), entries: &[entry] });
                assert_eq!(ours, Ok(arr.as_bool().unwrap()), "{kind:?} {row} by entry {entry}");
                seen += 1;
            }
        }
        assert_eq!(seen, 32);
    }
}
