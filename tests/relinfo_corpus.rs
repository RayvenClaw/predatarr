//! What the manual search reads in a release name (`indexers::relinfo`) against what the real Radarr
//! and Sonarr read in the same names, from the recordings of tests/filter_corpus.rs. The reader is
//! for showing, sorting and filtering, so it may differ here and there; how often is counted, and
//! the share may not fall. The counts, and the first names that differ:
//! `cargo test --test it relinfo_corpus -- --nocapture`.

use std::collections::{BTreeMap, BTreeSet};

use predatarr::indexers::relinfo;
use serde_json::Value;

/// One field: names read as the *arr reads them, all names compared, and those that differ.
#[derive(Default)]
struct Score {
    same: usize,
    all: usize,
    differ: Vec<String>,
}

type Scores = BTreeMap<&'static str, Score>;

fn compare<T: PartialEq + std::fmt::Debug>(s: &mut Scores, field: &'static str, title: &str, ours: &T, arr: &T) {
    let f = s.entry(field).or_default();
    f.all += 1;
    if ours == arr {
        f.same += 1;
    } else {
        f.differ.push(format!("{title:?}: ours {ours:?}, *arr {arr:?}"));
    }
}

/// The *arr's name of a language word, or `None` for one that names no single language.
fn arr_language(word: &str) -> Option<String> {
    Some(match word {
        "multi" | "dual" | "nordic" | "vostfr" => return None,
        "truefrench" | "vff" | "vfq" | "vfi" => "French".into(),
        "latino" => "Spanish (Latino)".into(),
        "castellano" => "Spanish".into(),
        "brazilian" => "Portuguese (Brazil)".into(),
        w => w[..1].to_uppercase() + &w[1..],
    })
}

fn languages(v: &Value) -> BTreeSet<String> {
    let names = v.as_array().into_iter().flatten().filter_map(Value::as_str);
    names.filter(|n| !matches!(*n, "Unknown" | "Original")).map(str::to_owned).collect()
}

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The shares of names read alike, in percent, that must hold: what was reached on 2026-12-29, less a
/// little. The rest is mostly on purpose: `[1080p]` at the end is a group to the *arr, and `HD-GRP` in
/// `Raw-HD-GRP`; neither tells a person who made the release.
const FLOORS: [(&str, &str, f64); 4] = [
    ("release shapes", "group", 94.0),
    ("release shapes", "languages", 98.5),
    ("random names", "group", 86.0),
    ("random names", "languages", 93.5),
];

fn read(s: &mut Scores, title: &str, arr_languages: &Value, group: &Value) {
    let ours = relinfo::parse(title);
    let langs: BTreeSet<String> = ours.languages.iter().filter_map(|l| arr_language(l)).collect();
    compare(s, "languages", title, &langs, &languages(arr_languages));
    let lower = |g: &str| g.to_lowercase();
    compare(s, "group", title, &ours.group.as_deref().map(lower), &group.as_str().map(lower));
}

/// Prints every share, and gives those below their floor.
fn report(app: &str, names: &str, s: &Scores) -> Vec<String> {
    let mut low = Vec::new();
    for (field, f) in s {
        let share = 100.0 * f.same as f64 / f.all as f64;
        eprintln!("{app}, {names}, {field}: {} of {} ({share:.1} %)", f.same, f.all);
        for d in f.differ.iter().step_by((f.differ.len() / 25).max(1)) {
            eprintln!("    {d}");
        }
        let floor = FLOORS.iter().find(|(n, f, _)| *n == names && f == field).unwrap().2;
        if share < floor {
            low.push(format!("{app}, {names}, {field}: {share:.1} % read alike, {floor} % expected"));
        }
    }
    low
}

#[test]
fn names_are_read_as_the_arr_reads_them() {
    let corpus = fixture("filter-corpus.json");
    let versions = fixture("filter-versions.json");
    let mut low = Vec::new();
    for app in ["radarr", "sonarr"] {
        let mut shaped = Scores::new();
        for t in corpus[app]["titles"].as_array().unwrap().iter().filter(|t| !t["quality"].is_null()) {
            read(&mut shaped, t["title"].as_str().unwrap(), &t["parsed_languages"], &t["group"]);
        }
        low.extend(report(app, "release shapes", &shaped));
        // Names thrown together at random, by the newest version that was asked.
        let mut random = Scores::new();
        for t in versions[app]["titles"].as_array().unwrap() {
            let Some(a) = t["answers"].as_array().and_then(|a| a.last()) else { continue };
            read(&mut random, t["title"].as_str().unwrap(), &a["languages"], &a["group"]);
        }
        low.extend(report(app, "random names", &random));
    }
    assert!(low.is_empty(), "{low:#?}");
}
