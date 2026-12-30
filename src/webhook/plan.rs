//! The `Webhook (predatarr)` entry (docs/specs/arr-webhook.md §6): what it should be, whether an
//! *arr notification is predatarr's, and what to do. Pure: no I/O.

use crate::hash::Sha256;
use serde_json::{Value, json};

use crate::arr::ArrKind;
use crate::hex;

pub const NAME: &str = "Webhook (predatarr)";
pub const SUFFIX: &str = " (predatarr)";
pub const USERNAME: &str = "predatarr";
/// The *arr's `method` select: 1 is POST.
const POST: i64 = 1;

/// Event switches on for every app that has them.
const ON: &[&str] = &[
    "onGrab",
    "onDownload",
    "onUpgrade",
    "onRename",
    "onHealthIssue",
    "onHealthRestored",
    "onApplicationUpdate",
    "onManualInteractionRequired",
];
const ON_RADARR: &[&str] = &["onMovieAdded", "onMovieDelete", "onMovieFileDelete"];
const ON_SONARR: &[&str] = &["onSeriesAdd", "onSeriesDelete", "onEpisodeFileDelete", "onImportComplete"];
const ON_LIDARR: &[&str] =
    &["onReleaseImport", "onArtistAdd", "onArtistDelete", "onAlbumDelete", "onTrackRetag", "onDownloadFailure"];
const ON_BOOKS: &[&str] = &[
    "onReleaseImport",
    "onAuthorAdded",
    "onBookAdded",
    "onAuthorDelete",
    "onBookDelete",
    "onBookFileDelete",
    "onBookRetag",
    "onDownloadFailure",
];
/// The upgrade's `Download` already says it.
const OFF: &[&str] = &["onMovieFileDeleteForUpgrade", "onEpisodeFileDeleteForUpgrade", "onBookFileDeleteForUpgrade"];

/// What predatarr wants in the *arr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desired {
    pub kind: ArrKind,
    pub url: String,
}

impl Desired {
    pub fn new(kind: ArrKind, address: &str, instance_id: i64) -> Self {
        Self { kind, url: format!("{}/hooks/{instance_id}", address.trim_end_matches('/')) }
    }

    fn flags(&self) -> impl Iterator<Item = (&'static str, bool)> {
        let own = match self.kind {
            ArrKind::Radarr | ArrKind::WhisparrV3 => ON_RADARR,
            ArrKind::Sonarr | ArrKind::Whisparr => ON_SONARR,
            ArrKind::Lidarr => ON_LIDARR,
            ArrKind::Readarr | ArrKind::Chaptarr => ON_BOOKS,
        };
        ON.iter().chain(own).map(|f| (*f, true)).chain(OFF.iter().map(|f| (*f, false)))
    }

    /// Changes whenever something pushed changes, the secret included (`secret_version`).
    pub fn hash(&self, secret_version: &str) -> String {
        let canonical = json!({ "kind": self.kind.as_str(), "url": self.url, "secret": secret_version }).to_string();
        hex::encode(Sha256::digest(canonical.as_bytes()))
    }
}

fn field<'a>(raw: &'a Value, name: &str) -> Option<&'a Value> {
    raw.get("fields")?.as_array()?.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(name))?.get("value")
}

fn field_str<'a>(raw: &'a Value, name: &str) -> &'a str {
    field(raw, name).and_then(Value::as_str).unwrap_or("")
}

/// Whether the *arr can send this event (a flag missing from `supportsOn…` is taken as supported
/// when the flag itself is there).
fn supports(raw: &Value, flag: &str) -> bool {
    let supports = format!("supportsO{}", &flag[1..]);
    raw.get(flag).is_some() && raw.get(&supports).and_then(Value::as_bool).unwrap_or(true)
}

/// Is this notification predatarr's (§6.3)? Its URL path names this instance; any origin, so a
/// changed address is repaired rather than duplicated.
pub fn is_managed(raw: &Value, instance_id: i64) -> bool {
    let name = raw.get("name").and_then(Value::as_str).unwrap_or("");
    let webhook = raw.get("implementation").and_then(Value::as_str) == Some("Webhook");
    let path = url::Url::parse(field_str(raw, "url")).map(|u| u.path().trim_end_matches('/').to_owned()).ok();
    let ours = path.is_some_and(|p| p.ends_with(&format!("/hooks/{instance_id}")));
    webhook && name.ends_with(SUFFIX) && ours && field_str(raw, "username") == USERNAME
}

/// Fields of a managed entry that differ from what predatarr wants (the password is never
/// compared: the *arr masks it, so the stored hash covers it).
pub fn drift(raw: &Value, want: &Desired) -> Vec<String> {
    let mut out = Vec::new();
    if raw.get("name").and_then(Value::as_str) != Some(NAME) {
        out.push("name".to_owned());
    }
    if field_str(raw, "url").trim_end_matches('/') != want.url {
        out.push("url".to_owned());
    }
    if field(raw, "method").and_then(Value::as_i64) != Some(POST) {
        out.push("method".to_owned());
    }
    for (flag, on) in want.flags() {
        if supports(raw, flag) && raw.get(flag).and_then(Value::as_bool) != Some(on) {
            out.push(flag.to_owned());
        }
    }
    if raw.get("includeHealthWarnings").is_some()
        && raw.get("includeHealthWarnings").and_then(Value::as_bool) != Some(true)
    {
        out.push("includeHealthWarnings".to_owned());
    }
    out
}

/// `base` (the schema's Webhook resource, or the entry as read back) made into the wanted entry.
pub fn resource(base: &Value, want: &Desired, secret: &str) -> Value {
    let mut r = base.clone();
    r["name"] = json!(NAME);
    for (flag, on) in want.flags() {
        if supports(base, flag) {
            r[flag] = json!(on);
        }
    }
    if r.get("includeHealthWarnings").is_some() {
        r["includeHealthWarnings"] = json!(true);
    }
    if r.get("id").is_none() {
        r["tags"] = json!([]);
    }
    if let Some(fields) = r.get_mut("fields").and_then(Value::as_array_mut) {
        for f in fields {
            let value = match f.get("name").and_then(Value::as_str) {
                Some("url") => json!(want.url),
                Some("method") => json!(POST),
                Some("username") => json!(USERNAME),
                Some("password") => json!(secret),
                _ => continue,
            };
            if let Some(o) = f.as_object_mut() {
                o.insert("value".into(), value);
            }
        }
    }
    r
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Create,
    Update { id: i64, changes: Vec<String> },
    Delete { id: i64 },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub actions: Vec<Action>,
    /// Names of the *arr's notifications predatarr did not make.
    pub unmanaged: Vec<String>,
    /// Why nothing can be created: `name_taken`.
    pub blocked: Option<&'static str>,
    /// The managed entry that stays.
    pub keep: Option<i64>,
}

/// `want` None: the webhook is off, every managed entry goes. `pushed` is the hash stored when the
/// entry was last written; a different `want.hash(secret_version)` means it must be written again.
pub fn plan(
    want: Option<&Desired>,
    existing: &[Value],
    instance_id: i64,
    pushed: Option<&str>,
    secret_version: &str,
) -> Plan {
    let mut p = Plan::default();
    let mut managed: Vec<&Value> = Vec::new();
    for e in existing {
        if is_managed(e, instance_id) {
            managed.push(e);
        } else {
            p.unmanaged.push(e.get("name").and_then(Value::as_str).unwrap_or("").chars().take(128).collect());
        }
    }
    managed.sort_by_key(|e| e.get("id").and_then(Value::as_i64).unwrap_or(i64::MAX));
    let ids: Vec<i64> = managed.iter().filter_map(|e| e.get("id").and_then(Value::as_i64)).collect();
    let Some(want) = want else {
        p.actions.extend(ids.into_iter().map(|id| Action::Delete { id }));
        return p;
    };
    match managed.first() {
        None => {
            let taken = existing.iter().any(|e| e.get("name").and_then(Value::as_str) == Some(NAME));
            if taken {
                p.blocked = Some("name_taken");
            } else {
                p.actions.push(Action::Create);
            }
        }
        Some(first) => {
            let id = ids[0];
            let mut changes = drift(first, want);
            if pushed != Some(want.hash(secret_version).as_str()) {
                changes.push("password".to_owned());
            }
            if !changes.is_empty() {
                p.actions.push(Action::Update { id, changes });
            }
            p.keep = Some(id);
            p.actions.extend(ids[1..].iter().map(|&id| Action::Delete { id }));
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDR: &str = "http://predatarr:9797";

    fn schema(sonarr: bool) -> Value {
        let mut r = json!({
            "name": "", "implementation": "Webhook", "configContract": "WebhookSettings",
            "includeHealthWarnings": false, "tags": [],
            "fields": [
                {"name": "url", "value": null}, {"name": "method", "value": 1},
                {"name": "username", "value": null}, {"name": "password", "value": null, "privacy": "password"},
                {"name": "headers", "value": []}
            ]
        });
        let flags: &[&str] = if sonarr {
            &[
                "onSeriesAdd",
                "onSeriesDelete",
                "onEpisodeFileDelete",
                "onEpisodeFileDeleteForUpgrade",
                "onImportComplete",
            ]
        } else {
            &["onMovieAdded", "onMovieDelete", "onMovieFileDelete", "onMovieFileDeleteForUpgrade"]
        };
        for f in ON.iter().chain(flags) {
            r[*f] = json!(false);
            r[format!("supportsO{}", &f[1..])] = json!(true);
        }
        r
    }

    fn entry(id: i64, want: &Desired) -> Value {
        let mut r = resource(&schema(want.kind == ArrKind::Sonarr), want, "s3cret");
        r["id"] = json!(id);
        if let Some(f) = r["fields"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "password") {
            f["value"] = json!("********");
        }
        r
    }

    #[test]
    fn the_resource_sets_only_supported_flags_and_the_credentials() {
        let want = Desired::new(ArrKind::Radarr, "http://predatarr:9797/", 7);
        assert_eq!(want.url, "http://predatarr:9797/hooks/7");
        let r = resource(&schema(false), &want, "s3cret");
        assert_eq!(r["name"], NAME);
        assert_eq!(r["onGrab"], true);
        assert_eq!(r["onMovieAdded"], true);
        assert_eq!(r["onMovieFileDeleteForUpgrade"], false);
        assert!(r.get("onSeriesAdd").is_none(), "Radarr has no series flags");
        assert_eq!(r["includeHealthWarnings"], true);
        assert_eq!(field_str(&r, "password"), "s3cret");
        assert_eq!(field_str(&r, "username"), USERNAME);
        let s = resource(&schema(true), &Desired::new(ArrKind::Sonarr, ADDR, 7), "x");
        assert_eq!(s["onImportComplete"], true);
        assert!(s.get("onMovieAdded").is_none());
        let mut unsupported = schema(false);
        unsupported["supportsOnRename"] = json!(false);
        assert_eq!(resource(&unsupported, &want, "x")["onRename"], false);
    }

    #[test]
    fn managed_means_name_url_and_username() {
        let want = Desired::new(ArrKind::Radarr, ADDR, 7);
        let mine = entry(3, &want);
        assert!(is_managed(&mine, 7));
        assert!(!is_managed(&mine, 8), "another instance's hook");
        let moved = entry(3, &Desired::new(ArrKind::Radarr, "https://elsewhere:1/base", 7));
        assert!(is_managed(&moved, 7), "a changed address is still ours");
        let mut renamed = mine.clone();
        renamed["name"] = json!("My hook");
        assert!(!is_managed(&renamed, 7));
        let mut user = mine.clone();
        user["fields"][2]["value"] = json!("someone");
        assert!(!is_managed(&user, 7));
        let mut other = mine.clone();
        other["implementation"] = json!("Discord");
        assert!(!is_managed(&other, 7));
        let mut prefix = mine;
        prefix["fields"][0]["value"] = json!("http://predatarr:9797/hooks/77");
        assert!(!is_managed(&prefix, 7));
    }

    #[test]
    fn plans() {
        let want = Desired::new(ArrKind::Radarr, ADDR, 7);
        let v = want.hash("v1");
        // Nothing there: create; a foreign entry is listed.
        let mut foreign = entry(1, &want);
        foreign["name"] = json!("Notifiarr");
        let p = plan(Some(&want), std::slice::from_ref(&foreign), 7, None, "v1");
        assert_eq!(p.actions, [Action::Create]);
        assert_eq!(p.unmanaged, ["Notifiarr"]);
        // In sync.
        let mine = entry(4, &want);
        let p = plan(Some(&want), std::slice::from_ref(&mine), 7, Some(&v), "v1");
        assert!(p.actions.is_empty());
        assert_eq!(p.keep, Some(4));
        // A rotated secret, a moved address, a switched-off flag.
        assert_eq!(
            plan(Some(&want), std::slice::from_ref(&mine), 7, Some(&v), "v2").actions,
            [Action::Update { id: 4, changes: vec!["password".into()] }]
        );
        let moved = Desired::new(ArrKind::Radarr, "https://predatarr:8443", 7);
        let p = plan(Some(&moved), std::slice::from_ref(&mine), 7, Some(&moved.hash("v1")), "v1");
        assert_eq!(p.actions, [Action::Update { id: 4, changes: vec!["url".into()] }]);
        let mut off = mine.clone();
        off["onGrab"] = json!(false);
        assert_eq!(
            plan(Some(&want), &[off], 7, Some(&v), "v1").actions,
            [Action::Update { id: 4, changes: vec!["onGrab".into()] }]
        );
        // A copy: the lower id stays.
        let p = plan(Some(&want), &[entry(9, &want), mine.clone()], 7, Some(&v), "v1");
        assert_eq!(p.actions, [Action::Delete { id: 9 }]);
        // Off: every managed entry goes, nothing else.
        assert_eq!(plan(None, &[mine, foreign.clone()], 7, Some(&v), "v1").actions, [Action::Delete { id: 4 }]);
        // Our name taken by an entry that is not ours.
        let mut squatter = entry(5, &want);
        squatter["fields"][2]["value"] = json!("admin");
        let p = plan(Some(&want), &[squatter], 7, None, "v1");
        assert_eq!(p.blocked, Some("name_taken"));
        assert!(p.actions.is_empty());
    }
}
