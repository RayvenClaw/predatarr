//! Handing an NZB to a download client (docs/specs/nzb-library.md, "Sending a release on").
//!
//! SABnzbd takes the file by `mode=addfile` (a multipart upload), NZBGet by the JSON-RPC method
//! `append` (the file in base64). Both are the clients' documented HTTP APIs. The address is checked
//! like an indexer's (https, or http when the client allows it; no login in the URL; link-local literals
//! refused) and the shared hardened client refuses names that resolve to link-local space. Redirects are
//! never followed, TLS is always verified, and an answer is never shown: only a stable code, because a
//! client's own text can echo the key back.

use std::time::Duration;

use crate::secrets::SecretString;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde_json::{Value, json};
use url::Url;

pub mod arr;
pub mod queue;

/// How long a client gets to answer: it parses the NZB before it does.
const TIMEOUT: Duration = Duration::from_secs(60);
/// What of an answer is read: a client's answer to an upload is a line of JSON.
const ANSWER_CAP: usize = 64 * 1024;
/// Longest category a client takes.
pub const CATEGORY_MAX: usize = 64;
/// Longest file name sent.
const FILE_NAME_MAX: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Sabnzbd,
    Nzbget,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "sabnzbd" => Some(Self::Sabnzbd),
            "nzbget" => Some(Self::Nzbget),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sabnzbd => "sabnzbd",
            Self::Nzbget => "nzbget",
        }
    }
}

/// One client, opened: its address and what it needs to log in.
pub struct Target {
    pub kind: Kind,
    pub base: Url,
    /// SABnzbd's API key, or NZBGet's password.
    pub secret: SecretString,
    /// NZBGet's user name.
    pub username: Option<String>,
    pub category: Option<String>,
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Target({})", self.kind.as_str())
    }
}

/// A category as the clients take it: letters, digits, space and `_ - . ( )`, up to [`CATEGORY_MAX`].
pub fn valid_category(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= CATEGORY_MAX
        && c.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-' | b'.' | b'(' | b')'))
}

impl Target {
    fn url(&self, path: &str, query: &[(&str, &str)]) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!("{}{path}", self.base.path().trim_end_matches('/')));
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        url
    }
}

/// The failure code of a request that did not get an answer.
fn transport(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        "unreachable"
    } else {
        "failed"
    }
}

/// The code for a status that is not a success.
fn status_code(status: reqwest::StatusCode) -> &'static str {
    match status.as_u16() {
        401 | 403 => "auth_failed",
        300..=399 => "redirected",
        400..=499 => "rejected",
        _ => "server_error",
    }
}

async fn read_answer(resp: reqwest::Response) -> Result<Vec<u8>, &'static str> {
    read_answer_capped(resp, ANSWER_CAP).await
}

async fn read_answer_capped(mut resp: reqwest::Response, cap: usize) -> Result<Vec<u8>, &'static str> {
    ok_status(&resp)?;
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| transport(&e))? {
        if body.len() + chunk.len() > cap {
            return Err("protocol");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn ok_status(resp: &reqwest::Response) -> Result<(), &'static str> {
    if resp.status().is_success() { Ok(()) } else { Err(status_code(resp.status())) }
}

fn json_of(body: &[u8]) -> Result<Value, &'static str> {
    serde_json::from_slice(body).map_err(|_| "protocol")
}

/// A file name the clients and a multipart header take: ASCII letters, digits and `._-{}`, with the
/// `{{key}}` of a release's password kept (both clients read it from the name).
pub fn file_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '{' | '}') { c } else { '_' })
        .collect();
    out.truncate(FILE_NAME_MAX);
    let out = out.trim_matches(|c| c == '_' || c == '.').to_owned();
    let out = if out.is_empty() { "release".to_owned() } else { out };
    if out.to_ascii_lowercase().ends_with(".nzb") { out } else { format!("{out}.nzb") }
}

/// Sends `nzb`, named `name` (without a path), to the client. `Ok(())` when the client says it took it.
pub async fn send(http: &reqwest::Client, t: &Target, name: &str, nzb: &[u8]) -> Result<(), &'static str> {
    let file = file_name(name);
    match t.kind {
        Kind::Sabnzbd => {
            let boundary = format!("predatarr{}", crate::hex::encode(crate::secrets::random_bytes::<12>()));
            let mut body = Vec::with_capacity(nzb.len() + 256);
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"name\"; filename=\"{file}\"\r\nContent-Type: application/x-nzb\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(nzb);
            body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
            let mut query = vec![("mode", "addfile"), ("output", "json"), ("apikey", t.secret.expose_secret())];
            if let Some(cat) = &t.category {
                query.push(("cat", cat));
            }
            let resp = http
                .post(t.url("/api", &query))
                .timeout(TIMEOUT)
                .header(CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
                .body(body)
                .send()
                .await
                .map_err(|e| transport(&e))?;
            let answer = json_of(&read_answer(resp).await?)?;
            sab_verdict(&answer)
        }
        Kind::Nzbget => {
            let params = json!([
                file,
                STANDARD.encode(nzb),
                t.category.as_deref().unwrap_or(""),
                0,
                false,
                false,
                "",
                0,
                "SCORE",
                []
            ]);
            let answer = nzbget_call(http, t, "append", params).await?;
            // The id of the new download; 0 (or less) means NZBGet refused the file.
            match answer.get("result").and_then(Value::as_i64) {
                Some(id) if id > 0 => Ok(()),
                Some(_) => Err("rejected"),
                None => Err("protocol"),
            }
        }
    }
}

fn sab_verdict(answer: &Value) -> Result<(), &'static str> {
    match answer.get("status") {
        Some(Value::Bool(true)) => Ok(()),
        Some(Value::Bool(false)) => {
            let reason = answer.get("error").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            Err(if reason.contains("api key") || reason.contains("apikey") { "auth_failed" } else { "rejected" })
        }
        _ => Err("protocol"),
    }
}

async fn nzbget_call(http: &reqwest::Client, t: &Target, method: &str, params: Value) -> Result<Value, &'static str> {
    nzbget_call_capped(http, t, method, params, ANSWER_CAP).await
}

async fn nzbget_call_capped(
    http: &reqwest::Client,
    t: &Target,
    method: &str,
    params: Value,
    cap: usize,
) -> Result<Value, &'static str> {
    let mut auth = HeaderValue::from_str(&format!(
        "Basic {}",
        STANDARD.encode(format!("{}:{}", t.username.as_deref().unwrap_or(""), t.secret.expose_secret()))
    ))
    .map_err(|_| "unreadable")?;
    auth.set_sensitive(true);
    let resp = http
        .post(t.url("/jsonrpc", &[]))
        .timeout(TIMEOUT)
        .header(AUTHORIZATION, auth)
        .json(&json!({ "method": method, "params": params, "id": 1 }))
        .send()
        .await
        .map_err(|e| transport(&e))?;
    let answer = json_of(&read_answer_capped(resp, cap).await?)?;
    if answer.get("error").is_some_and(|e| !e.is_null()) {
        return Err("rejected");
    }
    Ok(answer)
}

/// What a client's version looks like once it is safe to show: short, printable.
fn shown_version(v: &str) -> String {
    v.chars().filter(|c| c.is_ascii_graphic()).take(24).collect()
}

/// The Test button: proves the address and the login without adding anything. Returns the version.
pub async fn probe(http: &reqwest::Client, t: &Target) -> Result<String, &'static str> {
    match t.kind {
        Kind::Sabnzbd => {
            // `version` needs no key, so only `queue` proves it.
            let version = http
                .get(t.url("/api", &[("mode", "version"), ("output", "json")]))
                .timeout(TIMEOUT)
                .send()
                .await
                .map_err(|e| transport(&e))?;
            let version = json_of(&read_answer(version).await?)?;
            let queue = http
                .get(t.url(
                    "/api",
                    &[("mode", "queue"), ("limit", "1"), ("output", "json"), ("apikey", t.secret.expose_secret())],
                ))
                .timeout(TIMEOUT)
                .send()
                .await
                .map_err(|e| transport(&e))?;
            let queue = json_of(&read_answer(queue).await?)?;
            if queue.get("queue").is_none() {
                return sab_verdict(&queue).and(Err("protocol"));
            }
            version.get("version").and_then(Value::as_str).map(shown_version).ok_or("protocol")
        }
        Kind::Nzbget => {
            let answer = nzbget_call(http, t, "version", json!([])).await?;
            answer.get("result").and_then(Value::as_str).map(shown_version).ok_or("protocol")
        }
    }
}

/// The words for a failure code. Never the client's own text: that can echo a key back.
pub fn explain(code: &str) -> &'static str {
    match code {
        "timeout" => "The download client did not answer in time.",
        "unreachable" => "The download client could not be reached (or its certificate is not trusted).",
        "proxy" | "proxy_unusable" => "The proxy could not be used, so nothing was sent.",
        "auth_failed" => "The download client refused the key or login.",
        "rejected" => "The download client refused the file.",
        "redirected" => "The download client answered with a redirect, which is not followed. Use the final address.",
        "server_error" => "The download client failed to take the file.",
        "unreadable" => "The stored key cannot be read with this secret key. Enter it again.",
        "protocol" => "The answer is not from a SABnzbd or NZBGet this version understands.",
        _ => "Sending failed.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe_and_keep_the_key() {
        assert_eq!(file_name("The Show S01E02 1080p"), "The_Show_S01E02_1080p.nzb");
        assert_eq!(file_name("Name{{pw1}}"), "Name{{pw1}}.nzb");
        assert_eq!(file_name("a\"b\r\nc/../d.nzb"), "a_b__c_.._d.nzb");
        assert_eq!(file_name("..."), "release.nzb");
        assert!(file_name(&"x".repeat(500)).len() <= FILE_NAME_MAX + 4);
    }

    #[test]
    fn categories_are_plain() {
        assert!(valid_category("tv") && valid_category("Movies (4K)"));
        for bad in ["", "a/b", "a\"b", "a&b=c", &"x".repeat(65)] {
            assert!(!valid_category(bad), "{bad}");
        }
    }

    #[test]
    fn sabnzbd_verdicts() {
        assert_eq!(sab_verdict(&json!({"status": true, "nzo_ids": ["a"]})), Ok(()));
        assert_eq!(sab_verdict(&json!({"status": false, "error": "API Key Incorrect"})), Err("auth_failed"));
        assert_eq!(sab_verdict(&json!({"status": false, "error": "no file"})), Err("rejected"));
        assert_eq!(sab_verdict(&json!({"ok": 1})), Err("protocol"));
    }
}
