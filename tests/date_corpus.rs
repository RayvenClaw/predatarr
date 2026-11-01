//! Timestamps as the `time` crate read them, before `predatarr::date` replaced it: inputs from a
//! generator of well-formed, damaged and token-soup dates, with what each one meant.

use predatarr::date::{parse_rfc2822, parse_rfc3339};
use serde_json::Value;

fn cases(section: &str) -> Vec<(String, Option<i64>)> {
    let corpus: Value = serde_json::from_str(include_str!("fixtures/date-corpus.json")).unwrap();
    let list = corpus[section].as_array().unwrap();
    list.iter().map(|c| (c[0].as_str().unwrap().to_owned(), c[1].as_i64())).collect()
}

#[test]
fn rfc2822_reads_as_it_always_did() {
    let cases = cases("rfc2822");
    assert!(cases.len() > 300);
    assert!(cases.iter().filter(|c| c.1.is_some()).count() >= 200, "the corpus holds dates, not only refusals");
    for (input, want) in cases {
        assert_eq!(parse_rfc2822(&input), want, "{input:?}");
    }
}

#[test]
fn rfc3339_reads_as_it_always_did() {
    let cases = cases("rfc3339");
    assert!(cases.len() > 300);
    assert!(cases.iter().filter(|c| c.1.is_some()).count() >= 200, "the corpus holds dates, not only refusals");
    for (input, want) in cases {
        assert_eq!(parse_rfc3339(&input), want, "{input:?}");
    }
}
