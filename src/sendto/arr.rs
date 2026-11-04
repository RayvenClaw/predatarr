//! Pushing a release to Sonarr or Radarr (`POST /api/v3/release/push`), docs/specs/nzb-library.md
//! ("Sending a release on"). The *arr parses the title, matches it to a series or movie it knows,
//! decides with its own profile and rules, and grabs it itself when it approves: it fetches the NZB from
//! `downloadUrl`, which is why predatarr hands out a short-lived link to the saved NZB.
//!
//! This bypasses the usual rule that the *arr chooses (SPEC §6.3), so it is off for every instance until
//! the user switches it on, and it always names the *arr's own verdict: approved, or why not.

use reqwest::Method;
use serde_json::{Value, json};

use crate::arr::{ArrClient, ArrError};

/// Rejection lines kept, and their length.
const MAX_LINES: usize = 10;
const MAX_LINE: usize = 200;

/// What the *arr said about the release.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The *arr approved it and grabbed it.
    pub approved: bool,
    /// Why not, in the *arr's own words (shown to the user, never logged).
    pub rejections: Vec<String>,
}

fn line(s: &str) -> Option<String> {
    let s: String = s.chars().filter(|c| !c.is_control()).take(MAX_LINE).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// Reads the answer: a release (or a list of them) with `approved` and `rejections`, or a list of
/// validation failures with `errorMessage`.
pub fn read(status: u16, body: &[u8]) -> Result<Outcome, &'static str> {
    let v: Value = serde_json::from_slice(body).map_err(|_| "protocol")?;
    if (200..300).contains(&status) {
        let release = v.as_array().and_then(|a| a.first()).unwrap_or(&v);
        let approved = release.get("approved").and_then(Value::as_bool).ok_or("protocol")?;
        let rejected = release.get("rejected").and_then(Value::as_bool).unwrap_or(false);
        let rejections = release
            .get("rejections")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).filter_map(line).take(MAX_LINES).collect())
            .unwrap_or_default();
        return Ok(Outcome { approved: approved && !rejected, rejections });
    }
    // A 4xx is the *arr's validation: "Unable to parse", "Unknown series".
    let failures = v.as_array().into_iter().flatten();
    let rejections: Vec<String> = failures
        .filter_map(|f| f.get("errorMessage").and_then(Value::as_str))
        .filter_map(line)
        .take(MAX_LINES)
        .collect();
    Ok(Outcome { approved: false, rejections })
}

/// Pushes one release. `published` is a Unix time; `size` what the release weighs on Usenet.
pub async fn push(
    client: &ArrClient,
    title: &str,
    download_url: &str,
    size: Option<u64>,
    published: i64,
) -> Result<Outcome, ArrError> {
    let mut body = json!({
        "title": title,
        "downloadUrl": download_url,
        "protocol": "Usenet",
        "publishDate": crate::date::format_rfc3339(published).ok_or_else(|| ArrError::Invalid("push", "no date".into()))?,
        "indexer": "predatarr",
    });
    if let (Some(size), Some(o)) = (size, body.as_object_mut()) {
        o.insert("size".into(), json!(size));
    }
    let (status, bytes) = client.write(Method::POST, "/api/v3/release/push", &body).await?;
    read(status, &bytes).map_err(|_| ArrError::Invalid(client.kind.app_name(), "the answer to a release push".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approved_release_is_grabbed() {
        let o = read(200, br#"[{"approved":true,"rejected":false,"rejections":[]}]"#).unwrap();
        assert_eq!(o, Outcome { approved: true, rejections: vec![] });
    }

    #[test]
    fn a_rejected_one_says_why() {
        let o = read(200, br#"{"approved":false,"rejected":true,"rejections":["Not an upgrade","Size is too big"]}"#)
            .unwrap();
        assert!(!o.approved);
        assert_eq!(o.rejections, ["Not an upgrade", "Size is too big"]);
        let weird = read(200, br#"[{"approved":true,"rejected":true}]"#).unwrap();
        assert!(!weird.approved, "rejected wins");
    }

    #[test]
    fn a_validation_failure_is_not_approved() {
        let o = read(400, br#"[{"propertyName":"Title","errorMessage":"Unable to parse"}]"#).unwrap();
        assert_eq!(o, Outcome { approved: false, rejections: vec!["Unable to parse".into()] });
    }

    #[test]
    fn nonsense_is_a_protocol_error() {
        assert_eq!(read(200, b"<html>").unwrap_err(), "protocol");
        assert_eq!(read(200, br#"{"x":1}"#).unwrap_err(), "protocol");
        let long = format!(r#"{{"approved":false,"rejections":["{}\u0007"]}}"#, "x".repeat(500));
        assert!(read(200, long.as_bytes()).unwrap().rejections[0].len() <= MAX_LINE);
    }
}
