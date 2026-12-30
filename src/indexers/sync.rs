//! Index sync (docs/specs/indexer-proxy.md §6): give the *arr one entry per protocol that points
//! back at predatarr, which fans each request out to every linked indexer itself (§5.6). The *arr
//! then sends one request per search instead of one per indexer.
//!
//! `plan` is pure: desired entries and what the *arr has in, a list of actions out. `Syncer`
//! applies a plan. The *arr's entries are only touched when they are provably predatarr's: the
//! name ends in ` (predatarr)` **and** the base URL is exactly this instance's proxy URL for a
//! protocol (or, from before entries were combined, for an indexer id). Everything else is
//! reported as unmanaged and left alone.

use std::collections::{BTreeSet, HashMap};

use crate::hash::Sha256;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::xml::Caps;
use crate::arr::ArrKind;
use crate::db::indexers::{IndexerRow, LinkRow};
use crate::hex;

pub const SUFFIX: &str = " (predatarr)";

/// The combined entries' keys, which are also the last segment of their base URL.
pub const TORRENT: &str = "torrent";
pub const USENET: &str = "usenet";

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
    /// `torrent` or `usenet`.
    pub key: String,
    /// The indexers whose links this entry stands for (sync state is kept on each link).
    pub indexer_ids: Vec<i64>,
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

    /// Which managed entry this is, from a base URL `<prefix>/torrent`, `<prefix>/usenet` or, for an
    /// entry made before entries were combined, `<prefix>/<indexer id>` (prefix =
    /// `<proxy>/torznab/<instance>`).
    fn managed(&self, prefix: &str) -> Option<Managed> {
        if !self.name.ends_with(SUFFIX) {
            return None;
        }
        let rest = self.base_url.trim_end_matches('/').strip_prefix(prefix)?.strip_prefix('/')?;
        if rest == TORRENT || rest == USENET {
            return Some(Managed::Combined(rest.to_owned()));
        }
        (!rest.is_empty() && rest.len() <= 18 && rest.bytes().all(|b| b.is_ascii_digit()))
            .then(|| rest.parse().ok().map(Managed::PerIndexer))
            .flatten()
    }

    /// The protocol an entry is for, by its implementation.
    fn protocol_key(&self) -> &'static str {
        if self.raw.get("implementation").and_then(Value::as_str) == Some("Newznab") { USENET } else { TORRENT }
    }
}

/// Did predatarr's index sync make this entry (combined or per indexer) under `prefix`?
pub(crate) fn is_ours(e: &Existing, prefix: &str) -> bool {
    e.managed(prefix).is_some()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Managed {
    Combined(String),
    /// One indexer's own entry, as sync made them before entries were combined.
    PerIndexer(i64),
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Create {
        spec: Spec,
    },
    Update {
        id: i64,
        spec: Spec,
    },
    /// `replaced_by`: the key of the combined entry that takes over from an old per-indexer entry.
    /// Such a delete waits for that entry to be saved, and is not held back by the delete guard.
    Delete {
        id: i64,
        name: String,
        replaced_by: Option<String>,
    },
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

    /// Deletes the guard against a mass removal counts: not old entries a combined one replaces.
    pub fn guarded_deletes(&self) -> usize {
        self.actions.iter().filter(|a| matches!(a, Action::Delete { replaced_by: None, .. })).count()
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

/// `prefix`: `<proxy origin>/torznab/<instance id>`. `pushed`: entry key → the hash last pushed.
pub fn plan(
    level: Level,
    desired: &[(Spec, String)],
    actual: &[Existing],
    prefix: &str,
    pushed: &HashMap<String, String>,
) -> Plan {
    let mut plan = Plan::default();
    let mut managed: HashMap<String, Vec<&Existing>> = HashMap::new();
    let mut per_indexer: Vec<&Existing> = Vec::new();
    for e in actual {
        match e.managed(prefix) {
            Some(Managed::Combined(key)) => managed.entry(key).or_default().push(e),
            Some(Managed::PerIndexer(_)) => per_indexer.push(e),
            None => plan.unmanaged.push(e.name.clone()),
        }
    }
    let wanted: BTreeSet<&str> = desired.iter().map(|(s, _)| s.key.as_str()).collect();
    for (spec, key_version) in desired {
        let found = managed.get(&spec.key).map(Vec::as_slice).unwrap_or_default();
        match found.split_first() {
            None => plan.actions.push(Action::Create { spec: spec.clone() }),
            Some((first, dupes)) => {
                for d in dupes {
                    plan.actions.push(Action::Delete { id: d.id, name: d.name.clone(), replaced_by: None });
                }
                let stale = pushed.get(&spec.key).is_none_or(|h| *h != spec.hash(key_version));
                if level == Level::Full && (differs(first, spec) || stale) {
                    plan.actions.push(Action::Update { id: first.id, spec: spec.clone() });
                } else {
                    plan.in_sync += 1;
                }
            }
        }
    }
    for (key, entries) in &managed {
        if !wanted.contains(key.as_str()) {
            for e in entries {
                plan.actions.push(Action::Delete { id: e.id, name: e.name.clone(), replaced_by: None });
            }
        }
    }
    // Entries from before entries were combined: the combined entry of their protocol replaces them.
    for e in per_indexer {
        let key = e.protocol_key();
        let replaced_by = wanted.contains(key).then(|| key.to_owned());
        plan.actions.push(Action::Delete { id: e.id, name: e.name.clone(), replaced_by });
    }
    plan.actions.sort_by(|a, b| {
        let rank = |a: &Action| match a {
            Action::Create { spec } => (0, spec.key.clone(), 0),
            Action::Update { spec, .. } => (1, spec.key.clone(), 0),
            Action::Delete { id, name, .. } => (2, name.clone(), *id),
        };
        rank(a).cmp(&rank(b))
    });
    plan.unmanaged.sort();
    plan
}

/// Newznab's category of audiobooks.
const AUDIOBOOKS: u32 = 3030;

/// Categories an entry should list when the link names none: the app's own range of the
/// indexer's categories (Sonarr: the anime family split off).
pub fn default_categories(kind: ArrKind, caps: Option<&Caps>) -> (Vec<u32>, Vec<u32>) {
    let Some(caps) = caps else { return (Vec::new(), Vec::new()) };
    let ids: BTreeSet<u32> =
        caps.categories.iter().flat_map(|c| std::iter::once(c.id).chain(c.subs.iter().map(|s| s.id))).collect();
    let of = |own: fn(u32) -> bool| (ids.iter().copied().filter(|&i| own(i)).collect(), Vec::new());
    match kind {
        ArrKind::Radarr => of(|i| (2000..3000).contains(&i)),
        // Audiobooks have a place of their own among the audio categories.
        ArrKind::Lidarr => of(|i| (3000..4000).contains(&i) && i != AUDIOBOOKS),
        // Some indexers file ebooks under "other" (8010), as Readarr assumes too.
        ArrKind::Readarr | ArrKind::Chaptarr => of(|i| (7000..8000).contains(&i) || i == AUDIOBOOKS || i == 8010),
        ArrKind::Whisparr | ArrKind::WhisparrV3 => of(|i| (6000..7000).contains(&i)),
        ArrKind::Sonarr => {
            let tv = ids.iter().copied().filter(|i| (5000..6000).contains(i));
            let (anime, plain): (Vec<u32>, Vec<u32>) = tv.partition(|i| (5070..5080).contains(i));
            (plain, anime)
        }
    }
}

/// The categories a link gives its instance: the ones chosen, else the indexer's movie or TV range
/// (Sonarr: the anime family split off).
pub fn link_categories(kind: ArrKind, ix: &IndexerRow, link: &LinkRow) -> (Vec<u32>, Vec<u32>) {
    let caps = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<Caps>(j).ok());
    let chosen: Vec<u32> = serde_json::from_str(&link.categories_json).unwrap_or_default();
    if chosen.is_empty() {
        return default_categories(kind, caps.as_ref());
    }
    let mut c = chosen;
    c.sort_unstable();
    c.dedup();
    if kind == ArrKind::Sonarr {
        let (anime, plain): (Vec<u32>, Vec<u32>) = c.into_iter().partition(|i| (5070..5080).contains(i));
        (plain, anime)
    } else {
        (c, Vec::new())
    }
}

/// Whether the indexer has anything for the app. "Link to every instance" also links a movie
/// indexer to Lidarr: an entry without a category of its own would only fail the app's test. A
/// category chosen by hand, and an indexer whose categories are not known yet, count.
pub fn serves(kind: ArrKind, ix: &IndexerRow, link: &LinkRow) -> bool {
    if kind.main().is_some() {
        return true;
    }
    let known = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<Caps>(j).ok());
    known.is_none_or(|c| c.categories.is_empty()) || !link_categories(kind, ix, link).0.is_empty()
}

/// The one entry for every enabled link of a protocol (`pairs`, all of that protocol), or `None`
/// without any. The *arr's per-entry settings become what lets every link through: categories and
/// tags united, a flag on if any link has it, the best priority, the lowest seeder minimum. The
/// proxy narrows each request back down per link (§5.6).
pub fn combined_spec(kind: ArrKind, torrent: bool, pairs: &[(IndexerRow, LinkRow)], prefix: &str) -> Option<Spec> {
    if pairs.is_empty() {
        return None;
    }
    let mut categories = BTreeSet::new();
    let mut anime_categories = BTreeSet::new();
    let mut tags = BTreeSet::new();
    let mut untagged = false;
    for (ix, link) in pairs {
        let (c, a) = link_categories(kind, ix, link);
        categories.extend(c);
        anime_categories.extend(a);
        let t: Vec<String> = serde_json::from_str(&link.tags_json).unwrap_or_default();
        untagged |= t.is_empty();
        tags.extend(t);
    }
    let key = if torrent { TORRENT } else { USENET };
    let mut indexer_ids: Vec<i64> = pairs.iter().map(|(ix, _)| ix.id).collect();
    indexer_ids.sort_unstable();
    Some(Spec {
        key: key.to_owned(),
        indexer_ids,
        name: format!("{}{SUFFIX}", if torrent { "Torrent indexers" } else { "Usenet indexers" }),
        torrent,
        base_url: format!("{prefix}/{key}"),
        api_path: "/api".to_owned(),
        categories: categories.into_iter().collect(),
        anime_categories: anime_categories.into_iter().collect(),
        enable_rss: pairs.iter().any(|(_, l)| l.enable_rss),
        enable_auto: pairs.iter().any(|(_, l)| l.enable_auto),
        enable_interactive: pairs.iter().any(|(_, l)| l.enable_interactive),
        priority: pairs.iter().map(|(ix, l)| l.priority.unwrap_or(ix.priority)).min().unwrap_or(25),
        min_seeders: pairs.iter().map(|(_, l)| l.min_seeders).min().unwrap_or(1),
        // A link without tags reaches every item, so the entry must too.
        tags: if untagged { Vec::new() } else { tags.into_iter().collect() },
    })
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

    fn spec(key: &str) -> Spec {
        Spec {
            key: key.into(),
            indexer_ids: vec![1, 2],
            name: format!("{key}{SUFFIX}"),
            torrent: key == TORRENT,
            base_url: format!("{PREFIX}/{key}"),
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

    fn existing_as(id: i64, name: &str, base: &str, cats: &[u32], implementation: &str) -> Existing {
        Existing::from_raw(json!({
            "id": id, "name": name, "implementation": implementation, "enableRss": true, "enableAutomaticSearch": true,
            "enableInteractiveSearch": true, "priority": 25, "tags": [],
            "fields": [
                {"name": "baseUrl", "value": base}, {"name": "apiPath", "value": "/api"},
                {"name": "apiKey", "value": "********"}, {"name": "categories", "value": cats},
                {"name": "minimumSeeders", "value": 1}
            ]
        }))
        .unwrap()
    }

    fn existing(id: i64, name: &str, base: &str, cats: &[u32]) -> Existing {
        existing_as(id, name, base, cats, "Torznab")
    }

    fn hashes(specs: &[&Spec], key: &str) -> HashMap<String, String> {
        specs.iter().map(|s| (s.key.clone(), s.hash(key))).collect()
    }

    #[test]
    fn creates_what_is_missing_and_leaves_what_is_not_ours() {
        let theirs = existing(9, "ok (Prowlarr)", "http://prowlarr:9696/1/", &[2000]);
        let lookalike = existing(10, "torrent", &format!("{PREFIX}/torrent"), &[2000]);
        let other_instance = existing(11, "torrent (predatarr)", "https://predatarr:9797/torznab/8/torrent", &[2000]);
        let p = plan(
            Level::Full,
            &[(spec(TORRENT), "1".into())],
            &[theirs, lookalike, other_instance],
            PREFIX,
            &HashMap::new(),
        );
        assert_eq!(p.actions.len(), 1);
        assert!(matches!(&p.actions[0], Action::Create { spec } if spec.key == TORRENT));
        assert_eq!(p.unmanaged, vec!["ok (Prowlarr)", "torrent", "torrent (predatarr)"]);
        assert_eq!(p.deletes(), 0, "nothing that is not provably ours is ever deleted");
    }

    #[test]
    fn deletes_only_managed_entries_that_are_no_longer_wanted() {
        let t = spec(TORRENT);
        let usenet_gone = existing_as(5, "usenet (predatarr)", &format!("{PREFIX}/usenet/"), &[2000], "Newznab");
        let kept = existing(4, &t.name, &t.base_url, &[2000, 2040]);
        let p = plan(Level::AddRemove, &[(t.clone(), "1".into())], &[usenet_gone, kept], PREFIX, &hashes(&[&t], "1"));
        assert!(matches!(&p.actions[..], [Action::Delete { id: 5, replaced_by: None, .. }]));
        assert_eq!(p.guarded_deletes(), 1);
        assert_eq!(p.in_sync, 1);
    }

    #[test]
    fn the_combined_entry_replaces_the_old_per_indexer_entries_of_its_protocol() {
        let t = spec(TORRENT);
        let old_torrent = existing(4, "a (predatarr)", &format!("{PREFIX}/1"), &[2000]);
        let old_torrent2 = existing(5, "b (predatarr)", &format!("{PREFIX}/2/"), &[2000]);
        let old_usenet = existing_as(6, "c (predatarr)", &format!("{PREFIX}/3"), &[2000], "Newznab");
        let p = plan(
            Level::AddRemove,
            &[(t.clone(), "1".into())],
            &[old_torrent, old_torrent2, old_usenet],
            PREFIX,
            &HashMap::new(),
        );
        assert!(matches!(&p.actions[0], Action::Create { spec } if spec.key == TORRENT), "created first");
        let deletes: Vec<(i64, Option<&str>)> = p
            .actions
            .iter()
            .filter_map(|a| match a {
                Action::Delete { id, replaced_by, .. } => Some((*id, replaced_by.as_deref())),
                _ => None,
            })
            .collect();
        assert_eq!(deletes, vec![(4, Some(TORRENT)), (5, Some(TORRENT)), (6, None)]);
        assert_eq!(p.guarded_deletes(), 1, "replacing old entries is not a mass removal");
    }

    #[test]
    fn add_remove_never_edits_but_full_repairs_drift_and_key_rotation() {
        let s = spec(TORRENT);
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
        let s = spec(TORRENT);
        let a = existing(4, &s.name, &s.base_url, &[2000, 2040]);
        let b = existing(6, &s.name, &s.base_url, &[2000, 2040]);
        let p = plan(Level::AddRemove, &[(s.clone(), "1".into())], &[a, b], PREFIX, &hashes(&[&s], "1"));
        assert!(matches!(&p.actions[..], [Action::Delete { id: 6, .. }]));
    }

    #[test]
    fn an_empty_desired_list_removes_every_managed_entry_and_nothing_else() {
        let ours = existing(4, "a (predatarr)", &format!("{PREFIX}/torrent"), &[2000]);
        let theirs = existing(5, "b (predatarr)", "https://elsewhere/torznab/7/torrent", &[2000]);
        let p = plan(Level::AddRemove, &[], &[ours, theirs], PREFIX, &HashMap::new());
        assert_eq!(p.deletes(), 1);
        assert_eq!(p.unmanaged, vec!["b (predatarr)"]);
    }

    #[test]
    fn a_base_url_must_be_exactly_prefix_and_entry() {
        for (base, want) in [
            (format!("{PREFIX}/torrent"), Some(Managed::Combined(TORRENT.into()))),
            (format!("{PREFIX}/usenet/"), Some(Managed::Combined(USENET.into()))),
            (format!("{PREFIX}/12"), Some(Managed::PerIndexer(12))),
            (format!("{PREFIX}/12/"), Some(Managed::PerIndexer(12))),
            (format!("{PREFIX}/"), None),
            (format!("{PREFIX}/12/api"), None),
            (format!("{PREFIX}/torrents"), None),
            (format!("{PREFIX}2/1"), None),
            ("http://predatarr:9797/torznab/7/12".to_owned(), None),
        ] {
            let e = existing(1, "n (predatarr)", &base, &[]);
            assert_eq!(e.managed(PREFIX), want, "{base}");
        }
        assert!(existing(1, "n", &format!("{PREFIX}/torrent"), &[]).managed(PREFIX).is_none());
    }

    fn pair(
        id: i64,
        cats: &str,
        tags: &str,
        priority: Option<i64>,
        min_seeders: i64,
        rss: bool,
    ) -> (IndexerRow, LinkRow) {
        let ix = IndexerRow {
            id,
            name: format!("ix{id}"),
            protocol: "torrent".into(),
            base_url: "http://ix".into(),
            api_path: "/api".into(),
            api_key_enc: vec![],
            allow_http: true,
            enabled: true,
            priority: 25,
            timeout_s: 20,
            caps_json: None,
            caps_fetched_at: None,
            state: "ok".into(),
            failures: 0,
            auth_retries: 0,
            backoff_until: None,
            last_error: None,
            last_ok_at: None,
            queries_per_day: None,
            queries_unit: "day".to_owned(),
            grabs_unit: "day".to_owned(),
            use_reported_limits: false,
            grabs_per_day: None,
            min_interval_ms: 0,
            max_concurrent: 2,
            proxy_id: None,
            proxy_url_enc: None,
            legacy_proxy_url_enc: None,
            rss_prefetch_minutes: None,
            cache_max_age_minutes: None,
            ignores_ids: false,
            learned_queries_per_day: None,
            learned_at: None,
            account_ends_on: None,
            multi_languages_json: "[]".to_owned(),
            created_at: 0,
            updated_at: 0,
        };
        let link = LinkRow {
            indexer_id: id,
            instance_id: 7,
            enabled: true,
            categories_json: cats.into(),
            enable_rss: rss,
            enable_auto: true,
            enable_interactive: true,
            min_seeders,
            priority,
            arr_indexer_id: None,
            desired_hash: None,
            last_synced_at: None,
            last_sync_error: None,
            tags_json: tags.into(),
            titles_expand: true,
        };
        (ix, link)
    }

    #[test]
    fn the_combined_entry_lets_every_link_through() {
        let pairs =
            [pair(2, "[2000,2040]", r#"["fast"]"#, Some(10), 3, false), pair(1, "[2045]", r#"["x"]"#, None, 1, true)];
        let s = combined_spec(ArrKind::Radarr, true, &pairs, PREFIX).unwrap();
        assert_eq!((s.key.as_str(), s.base_url.as_str()), (TORRENT, format!("{PREFIX}/torrent").as_str()));
        assert_eq!(s.indexer_ids, vec![1, 2]);
        assert_eq!(s.categories, vec![2000, 2040, 2045]);
        assert_eq!((s.priority, s.min_seeders, s.enable_rss), (10, 1, true));
        assert_eq!(s.tags, vec!["fast", "x"]);
        let with_untagged = [pairs[0].clone(), pair(3, "[]", "[]", None, 1, true)];
        assert!(combined_spec(ArrKind::Radarr, true, &with_untagged, PREFIX).unwrap().tags.is_empty());
        assert!(combined_spec(ArrKind::Radarr, true, &[], PREFIX).is_none());
    }

    #[test]
    fn default_categories_follow_the_arr_kind() {
        let caps = Caps {
            max: 100,
            default: 100,
            api_max: None,
            grab_max: None,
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
        assert_eq!(default_categories(ArrKind::Lidarr, Some(&caps)), (vec![3000], vec![]));
        assert_eq!(default_categories(ArrKind::Readarr, Some(&caps)), (vec![], vec![]), "left out, see `serves`");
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
        let r = resource(&schema, &spec(TORRENT), "PROXYKEY", &HashMap::new());
        assert_eq!(r["name"], json!("torrent (predatarr)"));
        assert_eq!(r["enableRss"], json!(true));
        assert_eq!(r["tags"], json!([3]), "tags are left as they are when the link names none");
        assert!(r.get("presets").is_none() && r.get("infoLink").is_none());
        assert_eq!(field(&r, "baseUrl"), Some(&json!(format!("{PREFIX}/torrent"))));
        assert_eq!(field(&r, "apiKey"), Some(&json!("PROXYKEY")));
        assert_eq!(field(&r, "categories"), Some(&json!([2000, 2040])));
        assert_eq!(field(&r, "animeCategories"), Some(&json!([])), "an empty list leaves the *arr default");
        assert_eq!(field(&r, "multiLanguages"), Some(&json!([7])));
    }

    #[test]
    fn tags_are_compared_and_pushed_only_when_the_link_names_some() {
        let mut s = spec(TORRENT);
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
        let a = spec(TORRENT);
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

    #[test]
    fn each_app_gets_its_own_range_of_categories() {
        let sub = |id: u32| crate::indexers::xml::Sub { id, name: String::new() };
        let cat = |id: u32, subs: &[u32]| crate::indexers::xml::Category {
            id,
            name: String::new(),
            subs: subs.iter().map(|i| sub(*i)).collect(),
        };
        let caps = Caps {
            categories: vec![
                cat(2000, &[2040]),
                cat(3000, &[3010, 3030, 3040]),
                cat(5000, &[5040, 5070]),
                cat(6000, &[6040]),
                cat(7000, &[7020]),
                cat(8000, &[8010]),
            ],
            ..Caps::default()
        };
        let of = |kind| default_categories(kind, Some(&caps));
        assert_eq!(of(ArrKind::Radarr), (vec![2000, 2040], vec![]));
        assert_eq!(of(ArrKind::Sonarr), (vec![5000, 5040], vec![5070]));
        assert_eq!(of(ArrKind::Lidarr), (vec![3000, 3010, 3040], vec![]));
        assert_eq!(of(ArrKind::Readarr), (vec![3030, 7000, 7020, 8010], vec![]));
        assert_eq!(of(ArrKind::Chaptarr), of(ArrKind::Readarr));
        assert_eq!(of(ArrKind::Whisparr), (vec![6000, 6040], vec![]));
        assert_eq!(of(ArrKind::WhisparrV3), of(ArrKind::Whisparr));
    }
}
