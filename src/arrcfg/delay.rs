//! Delay profiles (docs/specs/arr-delay-profiles.md): the *arr waits before grabbing a release for
//! items whose target wants a language other than English, and a release that already scores the
//! language goes through at once. One managed profile per instance, marked by a tag of its own.
//! Pure: `super::delay_profiles` reads and writes.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const FEATURE: &str = "delay";
/// The tag that marks predatarr's delay profile. No item carries it.
pub const MARKER: &str = "predatarr-delay";
/// The default profile's fields predatarr may set, with its switch.
const DEFAULT_FIELDS: [&str; 5] = [
    "usenetDelay",
    "torrentDelay",
    "bypassIfHighestQuality",
    "bypassIfAboveCustomFormatScore",
    "minimumCustomFormatScore",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub minutes: i64,
    pub default_profile: bool,
}

/// An assignment tag of the instance and whether its target wants a language other than English.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRule {
    pub tag_id: i64,
    pub target: String,
    pub wants_other: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    pub profile_id: i64,
    pub field: String,
    pub before: Value,
    pub after: Value,
}

pub struct Inputs<'a> {
    pub tags: &'a [Value],
    pub profiles: &'a [Value],
    pub rules: &'a [TagRule],
    /// The default target (items without an assignment tag) wants a language other than English.
    pub default_wants_other: bool,
    /// The lowest positive score a format gives a wanted language; `None` when nothing scores one.
    pub bypass_score: Option<i64>,
    pub options: Options,
    pub recorded: &'a [Recorded],
    pub remove: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TagOut {
    pub label: String,
    pub target: String,
    pub covered: bool,
    pub why_not: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldEdit {
    pub field: String,
    pub from: Value,
    pub to: Value,
    pub restore: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Plan {
    /// The marker tag must be created first.
    pub create_marker: bool,
    /// The managed profile as it should be (`None`: there should be none).
    pub want: Option<Value>,
    /// `create`, `update` or `none`.
    pub action: String,
    pub update_id: Option<i64>,
    /// Fields of the managed profile that differ.
    pub changes: Vec<String>,
    pub delete: Vec<i64>,
    /// The user's default profile (only with its switch, or to put it back).
    pub default_edits: Vec<FieldEdit>,
    pub default_id: Option<i64>,
    pub forget: Vec<(i64, String)>,
    pub left: Vec<String>,
    #[serde(skip)]
    pub tags: Vec<TagOut>,
    /// Why nothing can be managed: `no_language_score`.
    #[serde(skip)]
    pub blocked: Option<String>,
    /// Untagged items want another language, but the default profile is not predatarr's to change.
    #[serde(skip)]
    pub default_uncovered: bool,
    /// Something predatarr wrote is still in the *arr, so Remove has work to do.
    #[serde(skip)]
    pub managed: bool,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        !self.create_marker
            && self.action == "none"
            && self.delete.is_empty()
            && self.default_edits.is_empty()
            && self.forget.is_empty()
    }

    pub fn hash(&self) -> String {
        let canonical = serde_json::to_string(self).unwrap_or_default();
        crate::hex::encode(&Sha256::digest(canonical.as_bytes())[..16])
    }
}

fn int(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(0)
}

fn tags_of(p: &Value) -> Vec<i64> {
    p.get("tags").and_then(Value::as_array).map(|t| t.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
}

/// The fields predatarr owns in its profile (everything but `id` and `order`).
const OWNED: [&str; 9] = [
    "enableUsenet",
    "enableTorrent",
    "preferredProtocol",
    "usenetDelay",
    "torrentDelay",
    "bypassIfHighestQuality",
    "bypassIfAboveCustomFormatScore",
    "minimumCustomFormatScore",
    "tags",
];

pub fn plan(inp: &Inputs<'_>) -> Plan {
    let mut out = Plan { action: "none".into(), ..Plan::default() };
    let marker = inp
        .tags
        .iter()
        .find(|t| t.get("label").and_then(Value::as_str) == Some(MARKER))
        .and_then(|t| t.get("id").and_then(Value::as_i64));
    let label = |id: i64| {
        inp.tags
            .iter()
            .find(|t| t.get("id").and_then(Value::as_i64) == Some(id))
            .and_then(|t| t.get("label").and_then(Value::as_str))
            .unwrap_or("?")
            .to_owned()
    };
    let default = inp.profiles.iter().find(|p| tags_of(p).is_empty());
    out.default_id = default.map(|p| int(p, "id"));
    let mut managed: Vec<&Value> =
        inp.profiles.iter().filter(|p| marker.is_some_and(|m| tags_of(p).contains(&m))).collect();
    managed.sort_by_key(|p| int(p, "id"));
    out.managed = !managed.is_empty() || !inp.recorded.is_empty();
    // Tags another (the user's) delay profile already lists.
    let taken: BTreeSet<i64> = inp
        .profiles
        .iter()
        .filter(|p| !managed.iter().any(|m| int(m, "id") == int(p, "id")))
        .flat_map(tags_of)
        .collect();

    if inp.bypass_score.is_none() && !inp.remove {
        out.blocked = Some("no_language_score".into());
    }
    let active = !inp.remove && inp.bypass_score.is_some();
    let mut covered = Vec::new();
    for r in inp.rules {
        let why_not = if !r.wants_other {
            Some("its target wants English".to_owned())
        } else if taken.contains(&r.tag_id) {
            Some("another delay profile lists this tag".to_owned())
        } else {
            None
        };
        if why_not.is_none() && active {
            covered.push(r.tag_id);
        }
        out.tags.push(TagOut {
            label: label(r.tag_id),
            target: r.target.clone(),
            covered: why_not.is_none() && active,
            why_not,
        });
    }
    covered.sort_unstable();
    covered.dedup();
    out.default_uncovered = inp.default_wants_other && !inp.options.default_profile;

    let score = inp.bypass_score.unwrap_or(0);
    let copy = |k: &str, fallback: Value| default.and_then(|d| d.get(k)).cloned().unwrap_or(fallback);
    if !covered.is_empty() {
        let mut tags = covered.clone();
        if let Some(m) = marker {
            tags.push(m);
        } else {
            out.create_marker = true;
        }
        let want = json!({
            "enableUsenet": copy("enableUsenet", json!(true)),
            "enableTorrent": copy("enableTorrent", json!(true)),
            "preferredProtocol": copy("preferredProtocol", json!("usenet")),
            "usenetDelay": inp.options.minutes,
            "torrentDelay": inp.options.minutes,
            "bypassIfHighestQuality": false,
            "bypassIfAboveCustomFormatScore": true,
            "minimumCustomFormatScore": score,
            "tags": tags,
        });
        match managed.first() {
            None => out.action = "create".into(),
            Some(m) => {
                let mut changes: Vec<String> = OWNED
                    .iter()
                    .filter(|k| {
                        if **k == "tags" {
                            // The marker is added once it exists; compare the rest.
                            let mut a = tags_of(m);
                            let mut b: Vec<i64> = covered.iter().copied().chain(marker).collect();
                            a.sort_unstable();
                            b.sort_unstable();
                            a != b
                        } else {
                            m.get(**k) != want.get(**k)
                        }
                    })
                    .map(|k| (*k).to_owned())
                    .collect();
                changes.dedup();
                if !changes.is_empty() {
                    out.action = "update".into();
                    out.update_id = Some(int(m, "id"));
                    out.changes = changes;
                }
            }
        }
        out.want = Some(want);
    }
    let keep = if covered.is_empty() { 0 } else { 1 };
    out.delete = managed.iter().skip(keep).map(|p| int(p, "id")).collect();

    // The user's default profile: only with its switch, and put back when that goes.
    if let Some(d) = default {
        let did = int(d, "id");
        let on = active && inp.options.default_profile && inp.default_wants_other;
        let target = [
            ("usenetDelay", json!(inp.options.minutes)),
            ("torrentDelay", json!(inp.options.minutes)),
            ("bypassIfHighestQuality", json!(false)),
            ("bypassIfAboveCustomFormatScore", json!(true)),
            ("minimumCustomFormatScore", json!(score)),
        ];
        for (field, to) in target {
            let current = d.get(field).cloned().unwrap_or(Value::Null);
            let rec = inp.recorded.iter().find(|r| r.profile_id == did && r.field == field);
            if on {
                if current != to {
                    out.default_edits.push(FieldEdit { field: field.into(), from: current, to, restore: false });
                }
            } else if let Some(r) = rec {
                if current == r.after {
                    out.default_edits.push(FieldEdit {
                        field: field.into(),
                        from: current,
                        to: r.before.clone(),
                        restore: true,
                    });
                } else {
                    out.left.push(format!("default delay profile: {field}"));
                }
                out.forget.push((did, field.into()));
            }
        }
        debug_assert!(out.default_edits.iter().all(|e| DEFAULT_FIELDS.contains(&e.field.as_str())));
    }
    out
}

/// Does `after` differ from `before` only in the default profile's fields predatarr may set?
pub fn only_default_fields(before: &Value, after: &Value) -> bool {
    let (Some(b), Some(a)) = (before.as_object(), after.as_object()) else { return false };
    b.keys().eq(a.keys()) && b.iter().all(|(k, v)| DEFAULT_FIELDS.contains(&k.as_str()) || a.get(k) == Some(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_profile() -> Value {
        // Both apps' default (probe).
        json!({ "id": 1, "enableUsenet": true, "enableTorrent": false, "preferredProtocol": "torrent", "usenetDelay": 0,
                "torrentDelay": 0, "bypassIfHighestQuality": true, "bypassIfAboveCustomFormatScore": false,
                "minimumCustomFormatScore": 0, "order": 2147483647, "tags": [] })
    }

    fn tags() -> Vec<Value> {
        vec![
            json!({ "id": 3, "label": "german" }),
            json!({ "id": 4, "label": "anime" }),
            json!({ "id": 5, "label": "english" }),
        ]
    }

    fn rules() -> Vec<TagRule> {
        vec![
            TagRule { tag_id: 3, target: "German household".into(), wants_other: true },
            TagRule { tag_id: 4, target: "Anime".into(), wants_other: true },
            TagRule { tag_id: 5, target: "English".into(), wants_other: false },
        ]
    }

    const OPT: Options = Options { minutes: 360, default_profile: false };

    fn run(
        tags: &[Value],
        profiles: &[Value],
        score: Option<i64>,
        recorded: &[Recorded],
        opt: Options,
        remove: bool,
    ) -> Plan {
        plan(&Inputs {
            tags,
            profiles,
            rules: &rules(),
            default_wants_other: true,
            bypass_score: score,
            options: opt,
            recorded,
            remove,
        })
    }

    #[test]
    fn a_profile_for_the_language_tags_with_the_bypass_score() {
        let mut user = default_profile();
        user["id"] = json!(2);
        user["tags"] = json!([4]);
        let p = run(&tags(), &[default_profile(), user], Some(1000), &[], OPT, false);
        assert!(p.create_marker);
        assert_eq!(p.action, "create");
        let want = p.want.unwrap();
        assert_eq!(want["tags"], json!([3]), "anime has a profile of its own, english wants English");
        assert_eq!(want["usenetDelay"], 360);
        assert_eq!(want["bypassIfHighestQuality"], false);
        assert_eq!(want["minimumCustomFormatScore"], 1000);
        assert_eq!(want["preferredProtocol"], "torrent", "the user's protocol choice is kept");
        assert!(p.default_uncovered);
        assert!(p.default_edits.is_empty(), "the default profile is the user's without the switch");
        let why: Vec<Option<&str>> = p.tags.iter().map(|t| t.why_not.as_deref()).collect();
        assert_eq!(why, [None, Some("another delay profile lists this tag"), Some("its target wants English")]);
    }

    #[test]
    fn nothing_scores_the_language_nothing_is_managed() {
        let p = run(&tags(), &[default_profile()], None, &[], OPT, false);
        assert_eq!(p.blocked.as_deref(), Some("no_language_score"));
        assert_eq!(p.action, "none");
        assert!(p.want.is_none());
    }

    #[test]
    fn the_marked_profile_is_repaired_and_a_copy_deleted() {
        let mut t = tags();
        t.push(json!({ "id": 9, "label": MARKER }));
        let mut ours = default_profile();
        ours["id"] = json!(6);
        // German and anime: no profile of the user's lists either here.
        ours["tags"] = json!([3, 4, 9]);
        ours["usenetDelay"] = json!(360);
        ours["torrentDelay"] = json!(360);
        ours["bypassIfHighestQuality"] = json!(false);
        ours["bypassIfAboveCustomFormatScore"] = json!(true);
        ours["minimumCustomFormatScore"] = json!(1000);
        let p = run(&t, &[default_profile(), ours.clone()], Some(1000), &[], OPT, false);
        assert_eq!((p.action.as_str(), p.create_marker), ("none", false), "{p:?}");
        assert!(p.is_empty());
        let mut copy = ours.clone();
        copy["id"] = json!(7);
        ours["torrentDelay"] = json!(5);
        let p = run(&t, &[default_profile(), ours, copy], Some(1000), &[], OPT, false);
        assert_eq!((p.action.as_str(), p.update_id), ("update", Some(6)));
        assert_eq!(p.changes, ["torrentDelay"]);
        assert_eq!(p.delete, [7]);
        // Remove: every marked profile goes.
        let mut ours = default_profile();
        ours["id"] = json!(6);
        ours["tags"] = json!([3, 9]);
        let p = run(&t, &[default_profile(), ours], Some(1000), &[], OPT, true);
        assert_eq!(p.delete, [6]);
        assert!(p.want.is_none());
    }

    #[test]
    fn the_default_profile_only_with_its_switch_and_back() {
        let on = Options { minutes: 120, default_profile: true };
        let p = run(&tags(), &[default_profile()], Some(1000), &[], on, false);
        let fields: Vec<&str> = p.default_edits.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, DEFAULT_FIELDS);
        let mut changed = default_profile();
        for e in &p.default_edits {
            changed[e.field.as_str()] = e.to.clone();
        }
        assert!(only_default_fields(&default_profile(), &changed));
        let mut bad = changed.clone();
        bad["preferredProtocol"] = json!("usenet");
        assert!(!only_default_fields(&default_profile(), &bad));
        // Switched off: put back what still holds predatarr's value.
        let recorded: Vec<Recorded> = p
            .default_edits
            .iter()
            .map(|e| Recorded { profile_id: 1, field: e.field.clone(), before: e.from.clone(), after: e.to.clone() })
            .collect();
        changed["usenetDelay"] = json!(30);
        let back = run(&tags(), &[changed], Some(1000), &recorded, OPT, false);
        assert_eq!(back.default_edits.len(), 4);
        assert!(back.default_edits.iter().all(|e| e.restore));
        assert_eq!(back.left, ["default delay profile: usenetDelay"]);
        assert_eq!(back.forget.len(), 5);
    }
}
