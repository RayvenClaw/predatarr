//! Index sync (docs/specs/indexer-proxy.md §6): make the *arr list the indexers predatarr
//! proxies, as Torznab/Newznab entries that point back at predatarr.
//!
//! `plan` is pure: desired entries and what the *arr has in, a list of actions out. `Syncer`
//! applies a plan. The *arr's entries are only touched when they are provably predatarr's: the
//! name ends in ` (predatarr)` **and** the base URL is exactly this instance's proxy URL for an
//! indexer id. Everything else is reported as unmanaged and left alone.

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::xml::Caps;
use crate::arr::ArrKind;
use crate::db::indexers::{IndexerRow, LinkRow};
use crate::hex;

pub const SUFFIX: &str = " (predatarr)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Off,
    AddRemove,
    Full,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::AddRemove => "add_remove",
            Self::Full => "full",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "add_remove" => Self::AddRemove,
            "full" => Self::Full,
            _ => Self::Off,
        }
    }
}

/// What one *arr entry should look like (no secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Spec {
    pub indexer_id: i64,
    pub name: String,
    pub torrent: bool,
    pub base_url: String,
    pub api_path: String,
    pub categories: Vec<u32>,
    pub anime_categories: Vec<u32>,
    pub enable_rss: bool,
    pub enable_auto: bool,
    pub enable_interactive: bool,
    pub priority: i64,
    pub min_seeders: i64,
    /// Tag labels the entry should carry (empty: leave the entry's tags alone).
    pub tags: Vec<String>,
}

impl Spec {
    /// Changes whenever something pushed changes, including the proxy key (`key_version` identifies it).
    pub fn hash(&self, key_version: &str) -> String {
        let canonical = serde_json::to_string(&json!({ "spec": self, "key": key_version })).unwrap_or_default();
        hex::encode(Sha256::digest(canonical.as_bytes()))
    }
}

/// The part of an *arr indexer resource the planner looks at.
#[derive(Debug, Clone)]
pub struct Existing {
    pub id: i64,
    pub name: String,
    pub base_url: String,
    pub api_path: String,
    pub categories: Vec<u32>,
    pub anime_categories: Vec<u32>,
    pub enable_rss: bool,
    pub enable_auto: bool,
    pub enable_interactive: bool,
    pub priority: i64,
    pub min_seeders: Option<i64>,
    /// The entry's tag ids, and their labels once `label_tags` has run.
    pub tag_ids: Vec<i64>,
    pub tags: Vec<String>,
    pub raw: Value,
}

fn field<'a>(raw: &'a Value, name: &str) -> Option<&'a Value> {
    raw.get("fields")?
        .as_array()?
        .iter()
        .find(|f| f.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|f| f.get("value"))
}

fn ints(v: Option<&Value>) -> Vec<u32> {
    let mut out: Vec<u32> = v
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect())
        .unwrap_or_default();
    out.sort_unstable();
    out.dedup();
    out
}

impl Existing {
    pub fn from_raw(raw: Value) -> Option<Self> {
        let impl_name = raw.get("implementation")?.as_str()?;
        if !matches!(impl_name, "Torznab" | "Newznab") {
            // Other implementations can't be ours; keep them for the unmanaged list.
        }
        Some(Self {
            id: raw.get("id")?.as_i64()?,
            name: raw.get("name")?.as_str()?.to_owned(),
            base_url: field(&raw, "baseUrl").and_then(Value::as_str).unwrap_or_default().to_owned(),
            api_path: field(&raw, "apiPath").and_then(Value::as_str).unwrap_or_default().to_owned(),
            categories: ints(field(&raw, "categories")),
            anime_categories: ints(field(&raw, "animeCategories")),
            enable_rss: raw.get("enableRss").and_then(Value::as_bool).unwrap_or(false),
            enable_auto: raw.get("enableAutomaticSearch").and_then(Value::as_bool).unwrap_or(false),
            enable_interactive: raw.get("enableInteractiveSearch").and_then(Value::as_bool).unwrap_or(false),
            priority: raw.get("priority").and_then(Value::as_i64).unwrap_or(25),
            min_seeders: field(&raw, "minimumSeeders").and_then(Value::as_i64),
            tag_ids: raw
                .get("tags")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default(),
            tags: Vec::new(),
            raw,
        })
    }

    /// Fill `tags` with the labels of `tag_ids` (`labels`: the instance's id → label).
    pub fn label_tags(&mut self, labels: &HashMap<i64, String>) {
        let mut t: Vec<String> = self.tag_ids.iter().filter_map(|i| labels.get(i).cloned()).collect();
        t.sort();
        t.dedup();
        self.tags = t;
    }

    /// The indexer id in a base URL of the form `<prefix>/<id>` (prefix = `<proxy>/torznab/<instance>`).
    fn managed_indexer(&self, prefix: &str) -> Option<i64> {
        if !self.name.ends_with(SUFFIX) {
            return None;
        }
        let rest = self.base_url.trim_end_matches('/').strip_prefix(prefix)?.strip_prefix('/')?;
        (!rest.is_empty() && rest.len() <= 18 && rest.bytes().all(|b| b.is_ascii_digit()))
            .then(|| rest.parse().ok())
            .flatten()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Create { spec: Spec },
    Update { id: i64, spec: Spec },
    Delete { id: i64, name: String, indexer_id: i64 },
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Plan {
    pub actions: Vec<Action>,
    /// Entries the *arr has that predatarr did not create: never changed, never deleted.
    pub unmanaged: Vec<String>,
    /// Entries predatarr manages and that are already as wanted.
    pub in_sync: usize,
}

impl Plan {
    pub fn deletes(&self) -> usize {
        self.actions.iter().filter(|a| matches!(a, Action::Delete { .. })).count()
    }
}

fn differs(e: &Existing, s: &Spec) -> bool {
    e.base_url.trim_end_matches('/') != s.base_url
        || e.api_path != s.api_path
        || e.enable_rss != s.enable_rss
        || e.enable_auto != s.enable_auto
        || e.enable_interactive != s.enable_interactive
        || e.priority != s.priority
        || (!s.categories.is_empty() && e.categories != s.categories)
        || (!s.anime_categories.is_empty() && e.anime_categories != s.anime_categories)
        || (s.torrent && e.min_seeders.is_some_and(|m| m != s.min_seeders))
        || (!s.tags.is_empty() && e.tags != s.tags)
}

/// `prefix`: `<proxy origin>/torznab/<instance id>`. `pushed`: indexer id → the hash last pushed.
pub fn plan(
    level: Level,
    desired: &[(Spec, String)],
    actual: &[Existing],
    prefix: &str,
    pushed: &HashMap<i64, String>,
) -> Plan {
    let mut plan = Plan::default();
    let mut managed: HashMap<i64, Vec<&Existing>> = HashMap::new();
    for e in actual {
        match e.managed_indexer(prefix) {
            Some(ix) => managed.entry(ix).or_default().push(e),
            None => plan.unmanaged.push(e.name.clone()),
        }
    }
    let wanted: BTreeSet<i64> = desired.iter().map(|(s, _)| s.indexer_id).collect();
    for (spec, key_version) in desired {
        let found = managed.get(&spec.indexer_id).map(Vec::as_slice).unwrap_or_default();
        match found.split_first() {
            None => plan.actions.push(Action::Create { spec: spec.clone() }),
            Some((first, dupes)) => {
                for d in dupes {
                    plan.actions.push(Action::Delete { id: d.id, name: d.name.clone(), indexer_id: spec.indexer_id });
                }
                let stale = pushed.get(&spec.indexer_id).is_none_or(|h| *h != spec.hash(key_version));
                if level == Level::Full && (differs(first, spec) || stale) {
                    plan.actions.push(Action::Update { id: first.id, spec: spec.clone() });
                } else {
                    plan.in_sync += 1;
                }
            }
        }
    }
    for (ix, entries) in &managed {
        if !wanted.contains(ix) {
            for e in entries {
                plan.actions.push(Action::Delete { id: e.id, name: e.name.clone(), indexer_id: *ix });
            }
        }
    }
    plan.actions.sort_by_key(|a| match a {
        Action::Create { spec } => (0, spec.indexer_id),
        Action::Update { spec, .. } => (1, spec.indexer_id),
        Action::Delete { indexer_id, .. } => (2, *indexer_id),
    });
    plan.unmanaged.sort();
    plan
}

/// Categories an entry should list when the link names none: the movie or TV range of the
/// indexer's own categories (Sonarr: the anime family split off).
pub fn default_categories(kind: ArrKind, caps: Option<&Caps>) -> (Vec<u32>, Vec<u32>) {
    let Some(caps) = caps else { return (Vec::new(), Vec::new()) };
    let ids: BTreeSet<u32> =
        caps.categories.iter().flat_map(|c| std::iter::once(c.id).chain(c.subs.iter().map(|s| s.id))).collect();
    match kind {
        ArrKind::Radarr => (ids.into_iter().filter(|i| (2000..3000).contains(i)).collect(), Vec::new()),
        ArrKind::Sonarr => {
            let tv = ids.iter().copied().filter(|i| (5000..6000).contains(i));
            let (anime, plain): (Vec<u32>, Vec<u32>) = tv.partition(|i| (5070..5080).contains(i));
            (plain, anime)
        }
    }
}

/// The desired entry for a link.
pub fn spec_for(kind: ArrKind, ix: &IndexerRow, link: &LinkRow, prefix: &str) -> Spec {
    let caps = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<Caps>(j).ok());
    let chosen: Vec<u32> = serde_json::from_str(&link.categories_json).unwrap_or_default();
    let (mut categories, mut anime_categories) = default_categories(kind, caps.as_ref());
    if !chosen.is_empty() {
        let mut c = chosen.clone();
        c.sort_unstable();
        c.dedup();
        if kind == ArrKind::Sonarr {
            anime_categories = c.iter().copied().filter(|i| (5070..5080).contains(i)).collect();
            categories = c.into_iter().filter(|i| !(5070..5080).contains(i)).collect();
        } else {
            categories = c;
            anime_categories = Vec::new();
        }
    }
    Spec {
        indexer_id: ix.id,
        name: format!("{}{SUFFIX}", ix.name),
        torrent: ix.protocol == "torrent",
        base_url: format!("{prefix}/{}", ix.id),
        api_path: "/api".to_owned(),
        categories,
        anime_categories,
        enable_rss: link.enable_rss,
        enable_auto: link.enable_auto,
        enable_interactive: link.enable_interactive,
        priority: link.priority.unwrap_or(ix.priority),
        min_seeders: link.min_seeders,
        tags: serde_json::from_str(&link.tags_json).unwrap_or_default(),
    }
}

/// Build the resource to POST/PUT from a schema entry (create) or the existing entry (update),
/// setting only the fields predatarr owns. The proxy key goes into `apiKey`.
pub fn resource(base: &Value, spec: &Spec, proxy_key: &str, tag_ids: &HashMap<String, i64>) -> Value {
    let mut r = base.clone();
    if let Some(o) = r.as_object_mut() {
        if !spec.tags.is_empty() {
            let ids: Vec<i64> = spec.tags.iter().filter_map(|t| tag_ids.get(t).copied()).collect();
            o.insert("tags".into(), json!(ids));
        }
        o.insert("name".into(), json!(spec.name));
        o.insert("enableRss".into(), json!(spec.enable_rss));
        o.insert("enableAutomaticSearch".into(), json!(spec.enable_auto));
        o.insert("enableInteractiveSearch".into(), json!(spec.enable_interactive));
        o.insert("priority".into(), json!(spec.priority));
        // Read-only descriptors the schema carries; the API does not want them back.
        for k in ["presets", "infoLink", "implementationName"] {
            o.remove(k);
        }
    }
    if let Some(fields) = r.get_mut("fields").and_then(Value::as_array_mut) {
        for f in fields {
            let Some(name) = f.get("name").and_then(Value::as_str).map(str::to_owned) else { continue };
            let value = match name.as_str() {
                "baseUrl" => Some(json!(spec.base_url)),
                "apiPath" => Some(json!(spec.api_path)),
                "apiKey" => Some(json!(proxy_key)),
                "categories" if !spec.categories.is_empty() => Some(json!(spec.categories)),
                "animeCategories" if !spec.anime_categories.is_empty() => Some(json!(spec.anime_categories)),
                "minimumSeeders" if spec.torrent => Some(json!(spec.min_seeders)),
                _ => None,
            };
            if let (Some(v), Some(o)) = (value, f.as_object_mut()) {
                o.insert("value".into(), v);
            }
        }
    }
    r
}

/// The *arr echoes the request URL, key included, in its validation errors.
pub fn scrub(message: &str) -> String {
    let mut out = String::new();
    let mut rest = message;
    while let Some(i) = rest.find("apikey=") {
        out.push_str(&rest[..i]);
        out.push_str("apikey=…");
        let tail = &rest[i + 7..];
        let end = tail.find(['&', ' ', '"', '\'', ']', ')', '\\']).unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexers::xml::{Category, Sub};

    const PREFIX: &str = "https://predatarr:9797/torznab/7";

    fn spec(ix: i64) -> Spec {
        Spec {
            indexer_id: ix,
            name: format!("idx{ix}{SUFFIX}"),
            torrent: true,
            base_url: format!("{PREFIX}/{ix}"),
            api_path: "/api".into(),
            categories: vec![2000, 2040],
            anime_categories: vec![],
            enable_rss: true,
            enable_auto: true,
            enable_interactive: true,
            priority: 25,
            min_seeders: 1,
            tags: vec![],
        }
    }

    fn existing(id: i64, name: &str, base: &str, cats: &[u32]) -> Existing {
        Existing::from_raw(json!({
            "id": id, "name": name, "implementation": "Torznab", "enableRss": true, "enableAutomaticSearch": true,
            "enableInteractiveSearch": true, "priority": 25, "tags": [],
            "fields": [
                {"name": "baseUrl", "value": base}, {"name": "apiPath", "value": "/api"},
                {"name": "apiKey", "value": "********"}, {"name": "categories", "value": cats},
                {"name": "minimumSeeders", "value": 1}
            ]
        }))
        .unwrap()
    }

    fn hashes(specs: &[&Spec], key: &str) -> HashMap<i64, String> {
        specs.iter().map(|s| (s.indexer_id, s.hash(key))).collect()
    }

    #[test]
    fn creates_what_is_missing_and_leaves_what_is_not_ours() {
        let theirs = existing(9, "ok (Prowlarr)", "http://prowlarr:9696/1/", &[2000]);
        let lookalike = existing(10, "idx1", &format!("{PREFIX}/1"), &[2000]);
        let other_instance = existing(11, "idx1 (predatarr)", "https://predatarr:9797/torznab/8/1", &[2000]);
        let p =
            plan(Level::Full, &[(spec(1), "1".into())], &[theirs, lookalike, other_instance], PREFIX, &HashMap::new());
        assert_eq!(p.actions.len(), 1);
        assert!(matches!(&p.actions[0], Action::Create { spec } if spec.indexer_id == 1));
        assert_eq!(p.unmanaged, vec!["idx1", "idx1 (predatarr)", "ok (Prowlarr)"]);
        assert_eq!(p.deletes(), 0, "nothing that is not provably ours is ever deleted");
    }

    #[test]
    fn deletes_only_managed_entries_that_are_no_longer_wanted() {
        let s1 = spec(1);
        let ours_gone = existing(5, "idx2 (predatarr)", &format!("{PREFIX}/2/"), &[2000]);
        let ours_kept = existing(4, &s1.name, &s1.base_url, &[2000, 2040]);
        let p =
            plan(Level::AddRemove, &[(s1.clone(), "1".into())], &[ours_gone, ours_kept], PREFIX, &hashes(&[&s1], "1"));
        assert_eq!(p.actions.len(), 1);
        assert!(matches!(&p.actions[0], Action::Delete { id: 5, indexer_id: 2, .. }));
        assert_eq!(p.in_sync, 1);
    }

    #[test]
    fn add_remove_never_edits_but_full_repairs_drift_and_key_rotation() {
        let s = spec(1);
        let drifted = existing(4, &s.name, &s.base_url, &[2000]);
        let p = plan(
            Level::AddRemove,
            &[(s.clone(), "1".into())],
            std::slice::from_ref(&drifted),
            PREFIX,
            &hashes(&[&s], "1"),
        );
        assert!(p.actions.is_empty() && p.in_sync == 1);
        let p =
            plan(Level::Full, &[(s.clone(), "1".into())], std::slice::from_ref(&drifted), PREFIX, &hashes(&[&s], "1"));
        assert!(matches!(&p.actions[..], [Action::Update { id: 4, .. }]), "categories drifted");

        let same = existing(4, &s.name, &s.base_url, &[2000, 2040]);
        let p = plan(Level::Full, &[(s.clone(), "1".into())], std::slice::from_ref(&same), PREFIX, &hashes(&[&s], "1"));
        assert!(p.actions.is_empty(), "identical and already pushed: nothing to do");
        let p = plan(Level::Full, &[(s.clone(), "2".into())], std::slice::from_ref(&same), PREFIX, &hashes(&[&s], "1"));
        assert!(matches!(&p.actions[..], [Action::Update { id: 4, .. }]), "a rotated proxy key is pushed again");
        let p = plan(Level::Full, &[(s.clone(), "1".into())], std::slice::from_ref(&same), PREFIX, &HashMap::new());
        assert!(matches!(&p.actions[..], [Action::Update { .. }]), "never pushed before: push once");
    }

    #[test]
    fn duplicates_of_a_managed_entry_are_removed() {
        let s = spec(1);
        let a = existing(4, &s.name, &s.base_url, &[2000, 2040]);
        let b = existing(6, &s.name, &s.base_url, &[2000, 2040]);
        let p = plan(Level::AddRemove, &[(s.clone(), "1".into())], &[a, b], PREFIX, &hashes(&[&s], "1"));
        assert!(matches!(&p.actions[..], [Action::Delete { id: 6, .. }]));
    }

    #[test]
    fn an_empty_desired_list_removes_every_managed_entry_and_nothing_else() {
        let ours = existing(4, "a (predatarr)", &format!("{PREFIX}/1"), &[2000]);
        let theirs = existing(5, "b (predatarr)", "https://elsewhere/torznab/7/2", &[2000]);
        let p = plan(Level::AddRemove, &[], &[ours, theirs], PREFIX, &HashMap::new());
        assert_eq!(p.deletes(), 1);
        assert_eq!(p.unmanaged, vec!["b (predatarr)"]);
    }

    #[test]
    fn a_base_url_must_be_exactly_prefix_and_number() {
        for (base, ok) in [
            (format!("{PREFIX}/12"), true),
            (format!("{PREFIX}/12/"), true),
            (format!("{PREFIX}/"), false),
            (format!("{PREFIX}/12/api"), false),
            (format!("{PREFIX}/x"), false),
            (format!("{PREFIX}2/1"), false),
            ("http://predatarr:9797/torznab/7/12".to_owned(), false),
        ] {
            let e = existing(1, "n (predatarr)", &base, &[]);
            assert_eq!(e.managed_indexer(PREFIX).is_some(), ok, "{base}");
        }
        assert!(existing(1, "n", &format!("{PREFIX}/1"), &[]).managed_indexer(PREFIX).is_none());
    }

    #[test]
    fn default_categories_follow_the_arr_kind() {
        let caps = Caps {
            max: 100,
            default: 100,
            modes: vec![],
            categories: vec![
                Category { id: 2000, name: "Movies".into(), subs: vec![Sub { id: 2040, name: "HD".into() }] },
                Category {
                    id: 5000,
                    name: "TV".into(),
                    subs: vec![Sub { id: 5040, name: "HD".into() }, Sub { id: 5070, name: "Anime".into() }],
                },
                Category { id: 3000, name: "Audio".into(), subs: vec![] },
            ],
        };
        assert_eq!(default_categories(ArrKind::Radarr, Some(&caps)), (vec![2000, 2040], vec![]));
        assert_eq!(default_categories(ArrKind::Sonarr, Some(&caps)), (vec![5000, 5040], vec![5070]));
        assert_eq!(default_categories(ArrKind::Sonarr, None), (vec![], vec![]));
    }

    #[test]
    fn the_resource_sets_only_what_predatarr_owns() {
        let schema = json!({
            "id": 0, "name": "", "implementation": "Torznab", "configContract": "TorznabSettings", "implementationName": "Torznab",
            "infoLink": "x", "presets": [], "tags": [3], "enableRss": false, "enableAutomaticSearch": false,
            "enableInteractiveSearch": false, "priority": 25,
            "fields": [
                {"name": "baseUrl", "value": null}, {"name": "apiPath", "value": "/api"}, {"name": "apiKey", "value": null},
                {"name": "categories", "value": [2000, 2010]}, {"name": "animeCategories", "value": []},
                {"name": "minimumSeeders", "value": 1}, {"name": "multiLanguages", "value": [7]}
            ]
        });
        let r = resource(&schema, &spec(3), "PROXYKEY", &HashMap::new());
        assert_eq!(r["name"], json!("idx3 (predatarr)"));
        assert_eq!(r["enableRss"], json!(true));
        assert_eq!(r["tags"], json!([3]), "tags are left as they are when the link names none");
        assert!(r.get("presets").is_none() && r.get("infoLink").is_none());
        assert_eq!(field(&r, "baseUrl"), Some(&json!(format!("{PREFIX}/3"))));
        assert_eq!(field(&r, "apiKey"), Some(&json!("PROXYKEY")));
        assert_eq!(field(&r, "categories"), Some(&json!([2000, 2040])));
        assert_eq!(field(&r, "animeCategories"), Some(&json!([])), "an empty list leaves the *arr default");
        assert_eq!(field(&r, "multiLanguages"), Some(&json!([7])));
    }

    #[test]
    fn tags_are_compared_and_pushed_only_when_the_link_names_some() {
        let mut s = spec(1);
        let mut e = existing(4, &s.name, &s.base_url, &[2000, 2040]);
        e.tag_ids = vec![7, 8];
        let labels: HashMap<i64, String> = [(7, "x".to_owned()), (8, "fast".to_owned())].into();
        e.label_tags(&labels);
        assert_eq!(e.tags, vec!["fast", "x"]);
        assert!(!differs(&e, &s), "no tags wanted: the entry's own tags are not ours to judge");
        s.tags = vec!["fast".into(), "x".into()];
        assert!(!differs(&e, &s));
        s.tags = vec!["usenet".into()];
        assert!(differs(&e, &s));

        let schema = json!({ "tags": [3], "fields": [] });
        let ids: HashMap<String, i64> = [("usenet".to_owned(), 11), ("fast".to_owned(), 12)].into();
        s.tags = vec!["fast".into(), "usenet".into()];
        assert_eq!(resource(&schema, &s, "k", &ids)["tags"], json!([12, 11]));
    }

    #[test]
    fn spec_hash_covers_everything_pushed() {
        let a = spec(1);
        let mut b = a.clone();
        assert_eq!(a.hash("1"), b.hash("1"));
        assert_ne!(a.hash("1"), a.hash("2"));
        b.priority = 10;
        assert_ne!(a.hash("1"), b.hash("1"));
    }

    #[test]
    fn the_arr_echoed_key_is_scrubbed_from_messages() {
        let m = "HTTP request failed: [429] [GET] at [https://p:1/torznab/1/2/api?t=movie\\u0026apikey=SECRET123\\u0026offset=0] x";
        let s = scrub(m);
        assert!(!s.contains("SECRET123") && s.contains("apikey=…"), "{s}");
        assert!(scrub(&"a".repeat(1000)).len() <= 300);
    }
}
