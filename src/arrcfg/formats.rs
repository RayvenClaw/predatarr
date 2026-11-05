//! Language custom formats (docs/specs/arr-language-formats.md): one managed format per wanted
//! language, scored in the profiles whose items want it by the language's rank in their targets, with
//! the profile fields that would stop it from working. `plan` is pure; `super::apply` writes a plan.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::arr::ArrKind;
use crate::arr::models::{LANGUAGE_ANY, LanguageRef};
use crate::lang::Lang;
use crate::rules::AudioSet;

pub const SUFFIX: &str = " (predatarr)";
pub const FEATURE: &str = "formats";

/// The managed format's name for an *arr language.
pub fn format_name(arr_language: &str) -> String {
    format!("{arr_language} Audio{SUFFIX}")
}

/// What the instance's settings ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The most wanted language's score; each rank below gets a tenth of the one above.
    pub score: i64,
    pub raise_cutoff: bool,
    pub allow_upgrades: bool,
    pub language_any: bool,
}

/// Items on `profile_id` whose target wants `lang`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub profile_id: i64,
    pub lang: Lang,
    pub items: i64,
    /// The language's best rank in the targets of those items (0 = most wanted), from `ranks`.
    pub rank: u32,
}

/// The preferred alternatives of one target used by items on `profile_id`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Preferred {
    pub profile_id: i64,
    pub alternatives: Vec<AudioSet>,
}

/// Each language of `sets` (a target's preferred alternatives, in order) with its rank, 0 the most
/// wanted. A language that is enough alone ranks by the first alternative that takes it alone; the
/// languages of one `any_of` share a rank. A language wanted only together with others ranks below
/// all of those, in the order of its alternatives. German + English, German, English gives German 0
/// and English 1: German alone beats English alone, and both together beat either.
pub fn ranks(sets: &[AudioSet]) -> Vec<(Lang, u32)> {
    let mut out: Vec<(Lang, u32)> = Vec::new();
    let mut level = 0;
    let alone = sets.iter().filter(|s| !s.all || s.langs.len() == 1);
    let together = sets.iter().filter(|s| s.all && s.langs.len() > 1);
    for s in alone.chain(together) {
        let new: Vec<Lang> = s.langs.iter().copied().filter(|l| !out.iter().any(|(x, _)| x == l)).collect();
        if !new.is_empty() {
            out.extend(new.into_iter().map(|l| (l, level)));
            level += 1;
        }
    }
    out
}

/// The score of a rank: `top`, a tenth of it for rank 1, a hundredth for rank 2, never below 1. A
/// rank's score stays above the sum of all lower ones, so a better language always wins.
pub fn rank_score(top: i64, rank: u32) -> i64 {
    (top / 10_i64.pow(rank.min(18))).max(1)
}

/// A profile field predatarr changed, and what it held before (`arr_change`).
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    pub profile_id: i64,
    pub field: String,
    pub before: Value,
    pub after: Value,
}

pub struct Inputs<'a> {
    pub kind: ArrKind,
    pub languages: &'a [LanguageRef],
    pub profiles: &'a [Value],
    pub formats: &'a [Value],
    pub wanted: &'a [Wanted],
    /// The cutoff each target needs: the weakest of its preferred alternatives.
    pub preferred: &'a [Preferred],
    pub options: Options,
    pub recorded: &'a [Recorded],
    /// Remove everything predatarr made and put back what it changed.
    pub remove: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewFormat {
    pub lang: String,
    pub arr_language_id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScoreEdit {
    pub format_id: i64,
    pub name: String,
    pub from: i64,
    pub to: i64,
}

/// One profile field changed (or put back): `field` is `cutoffFormatScore`, `upgradeAllowed` or
/// `language`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldEdit {
    pub field: String,
    pub from: Value,
    pub to: Value,
    /// A recorded change being undone, not a new one.
    pub restore: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProfileEdit {
    pub profile_id: i64,
    pub name: String,
    pub scores: Vec<ScoreEdit>,
    pub fields: Vec<FieldEdit>,
}

/// One row of the preview: a profile and a language its items want.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub profile_id: i64,
    pub profile_name: String,
    pub items: i64,
    pub language: String,
    pub score_before: i64,
    pub score_after: i64,
    /// A format of the user's already scores the language here; predatarr's stays at 0.
    pub scored_by: Option<String>,
    pub cutoff_before: i64,
    pub cutoff_after: i64,
    pub upgrade_allowed_before: bool,
    pub upgrade_allowed_after: bool,
    pub language_before: Option<String>,
    pub language_after: Option<String>,
    /// Will a release in the language count as an upgrade once the plan is applied?
    pub fixable_after: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Plan {
    pub create: Vec<NewFormat>,
    /// `(format id, name)`.
    pub delete: Vec<(i64, String)>,
    pub profiles: Vec<ProfileEdit>,
    /// Records to drop: their change was undone, or someone changed the field since.
    pub forget: Vec<(i64, String)>,
    /// Recorded changes someone changed since; left as they are.
    pub left: Vec<String>,
    #[serde(skip)]
    pub rows: Vec<Row>,
    /// Formats named like predatarr's that it did not make.
    #[serde(skip)]
    pub unmanaged: Vec<String>,
    /// Wanted languages predatarr cannot make a format for, with why.
    #[serde(skip)]
    pub skipped: Vec<String>,
    /// Something predatarr wrote is still in the *arr, so Remove has work to do.
    #[serde(skip)]
    pub managed: bool,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.create.is_empty() && self.delete.is_empty() && self.profiles.is_empty() && self.forget.is_empty()
    }

    /// Identifies the writes, so Apply writes exactly what the user saw.
    pub fn hash(&self) -> String {
        let canonical = serde_json::to_string(self).unwrap_or_default();
        crate::hex::encode(&Sha256::digest(canonical.as_bytes())[..16])
    }
}

fn int(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(0)
}

fn name_of(v: &Value) -> &str {
    v.get("name").and_then(Value::as_str).unwrap_or("")
}

/// The *arr language ids a format matches positively (non-negated, not "except" Language specs).
pub(crate) fn format_languages(f: &Value) -> Vec<i64> {
    let specs = f.get("specifications").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    specs
        .iter()
        .filter(|s| s.get("implementation").and_then(Value::as_str) == Some("LanguageSpecification"))
        .filter(|s| !s.get("negate").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|s| {
            let fields = s.get("fields")?.as_array()?;
            let field = |n: &str| fields.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(n));
            if field("exceptLanguage").and_then(|f| f.get("value")).and_then(Value::as_bool) == Some(true) {
                return None;
            }
            field("value")?.get("value")?.as_i64()
        })
        .collect()
}

/// Is this format predatarr's, and for which *arr language id? Its name ends in ` (predatarr)`,
/// it has exactly one required, non-negated Language specification, and its name names that
/// language.
pub fn managed_language(f: &Value, languages: &[LanguageRef]) -> Option<i64> {
    if !name_of(f).ends_with(SUFFIX) {
        return None;
    }
    let specs = f.get("specifications")?.as_array()?;
    let [spec] = specs.as_slice() else { return None };
    if spec.get("implementation").and_then(Value::as_str) != Some("LanguageSpecification")
        || spec.get("required").and_then(Value::as_bool) != Some(true)
    {
        return None;
    }
    let [id] = format_languages(f)[..] else { return None };
    let lang = languages.iter().find(|l| l.id == id)?;
    (name_of(f) == format_name(&lang.name)).then_some(id)
}

/// The resource to create for an *arr language.
pub fn format_resource(arr_language: &LanguageRef) -> Value {
    json!({
        "name": format_name(&arr_language.name),
        "includeCustomFormatWhenRenaming": false,
        "specifications": [{
            "name": arr_language.name,
            "implementation": "LanguageSpecification",
            "negate": false,
            "required": true,
            "fields": [{ "name": "value", "value": arr_language.id }, { "name": "exceptLanguage", "value": false }]
        }]
    })
}

fn language_label(v: Option<&Value>) -> Option<String> {
    v.filter(|l| !l.is_null()).map(|l| name_of(l).to_owned())
}

pub fn plan(inp: &Inputs<'_>) -> Plan {
    let mut out = Plan::default();
    let s = inp.options.score;
    // The *arr's id for each predatarr language (the first with that meaning).
    let mut arr_id: BTreeMap<Lang, &LanguageRef> = BTreeMap::new();
    for l in inp.languages.iter().filter(|l| l.id > 0) {
        if let Some(lang) = Lang::parse(&l.name) {
            arr_id.entry(lang).or_insert(l);
        }
    }
    let lang_of_id: HashMap<i64, Lang> =
        inp.languages.iter().filter_map(|l| Some((l.id, Lang::parse(&l.name)?))).collect();

    // predatarr's formats, by language.
    let mut managed: BTreeMap<Lang, (i64, String)> = BTreeMap::new();
    let mut managed_ids = BTreeSet::new();
    for f in inp.formats {
        match managed_language(f, inp.languages).and_then(|id| lang_of_id.get(&id)) {
            Some(lang) if !managed.contains_key(lang) => {
                managed.insert(*lang, (int(f, "id"), name_of(f).to_owned()));
                managed_ids.insert(int(f, "id"));
            }
            _ if name_of(f).ends_with(SUFFIX) => out.unmanaged.push(name_of(f).chars().take(128).collect()),
            _ => {}
        }
    }

    out.managed = !managed_ids.is_empty() || !inp.recorded.is_empty();

    let wanted: BTreeSet<Lang> = if inp.remove { BTreeSet::new() } else { inp.wanted.iter().map(|w| w.lang).collect() };
    let mut usable: BTreeSet<Lang> = BTreeSet::new();
    for &lang in &wanted {
        if managed.contains_key(&lang) {
            usable.insert(lang);
            continue;
        }
        let Some(al) = arr_id.get(&lang) else {
            out.skipped.push(format!("{}: the *arr has no such language", lang.name()));
            continue;
        };
        let name = format_name(&al.name);
        if inp.formats.iter().any(|f| name_of(f) == name) {
            out.skipped.push(format!("{}: a format named {name} exists that predatarr did not make", lang.name()));
            continue;
        }
        out.create.push(NewFormat { lang: lang.as_str().to_owned(), arr_language_id: al.id, name });
        usable.insert(lang);
    }
    for (lang, (id, name)) in &managed {
        if !wanted.contains(lang) {
            out.delete.push((*id, name.clone()));
        }
    }
    let deleted: BTreeSet<i64> = out.delete.iter().map(|(id, _)| *id).collect();

    for p in inp.profiles {
        let pid = int(p, "id");
        let pname = name_of(p).to_owned();
        let items = p.get("formatItems").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let score_of = |fid: i64| items.iter().find(|i| int(i, "format") == fid).map_or(0, |i| int(i, "score"));
        // A format of the user's that scores the language above 0 here.
        let user_scores = |lang: Lang| -> Option<String> {
            let ids: Vec<i64> = arr_id.get(&lang).map(|l| vec![l.id]).unwrap_or_default();
            items.iter().filter(|i| int(i, "score") > 0 && !managed_ids.contains(&int(i, "format"))).find_map(|i| {
                let f = inp.formats.iter().find(|f| int(f, "id") == int(i, "format"))?;
                format_languages(f).iter().any(|l| ids.contains(l)).then(|| name_of(f).to_owned())
            })
        };
        // What the user's formats give the language here.
        let user_score = |lang: Lang| -> i64 {
            let ids: Vec<i64> = arr_id.get(&lang).map(|l| vec![l.id]).unwrap_or_default();
            items
                .iter()
                .filter(|i| int(i, "score") > 0 && !managed_ids.contains(&int(i, "format")))
                .filter(|i| {
                    inp.formats
                        .iter()
                        .find(|f| int(f, "id") == int(i, "format"))
                        .is_some_and(|f| format_languages(f).iter().any(|l| ids.contains(l)))
                })
                .map(|i| int(i, "score"))
                .sum()
        };
        let rows: Vec<&Wanted> =
            inp.wanted.iter().filter(|w| w.profile_id == pid && usable.contains(&w.lang)).collect();
        let mut edit = ProfileEdit { profile_id: pid, name: pname.clone(), scores: vec![], fields: vec![] };
        let mut will_score = false;
        let mut desired: HashMap<Lang, i64> = HashMap::new();
        for &lang in &usable {
            let rank = rows.iter().filter(|w| w.lang == lang).map(|w| w.rank).min();
            let to = match rank {
                Some(r) if user_scores(lang).is_none() => rank_score(s, r),
                _ => 0,
            };
            will_score |= to > 0;
            desired.insert(lang, to);
            if let Some((fid, fname)) = managed.get(&lang)
                && !deleted.contains(fid)
            {
                let from = score_of(*fid);
                if from != to {
                    edit.scores.push(ScoreEdit { format_id: *fid, name: fname.clone(), from, to });
                }
            }
        }
        let rec = |field: &str| inp.recorded.iter().find(|r| r.profile_id == pid && r.field == field);
        let cutoff = int(p, "cutoffFormatScore");
        let upgrade = p.get("upgradeAllowed").and_then(Value::as_bool).unwrap_or(false);
        let language = p.get("language").filter(|l| !l.is_null());
        let mut cutoff_after = cutoff;
        let mut upgrade_after = upgrade;
        let mut language_after = language.cloned();
        if will_score {
            if inp.options.raise_cutoff {
                // A release's score here in a language: predatarr's format plus the user's.
                let lang_score = |l: Lang| desired.get(&l).copied().unwrap_or(0) + user_score(l);
                let alternative = |a: &AudioSet| -> Option<i64> {
                    let scores = a.langs.iter().map(|l| lang_score(*l));
                    if a.all { Some(scores.sum()).filter(|n| *n > 0) } else { scores.filter(|n| *n > 0).min() }
                };
                // The weakest preferred alternative of each target must reach the cutoff; of
                // several targets on the profile, the one that asks most wins.
                let wanted_cutoff = inp
                    .preferred
                    .iter()
                    .filter(|p| p.profile_id == pid)
                    .filter_map(|p| p.alternatives.iter().filter_map(alternative).min())
                    .max()
                    .unwrap_or(s);
                // predatarr's own earlier raise, still in place, may move down to what the profile held
                // before it; a cutoff the user set is never lowered.
                let own = rec("cutoffFormatScore").filter(|r| r.after == json!(cutoff));
                let floor = own.and_then(|r| r.before.as_i64()).unwrap_or(cutoff);
                let to = floor.max(wanted_cutoff);
                if to != cutoff {
                    edit.fields.push(FieldEdit {
                        field: "cutoffFormatScore".into(),
                        from: json!(cutoff),
                        to: json!(to),
                        restore: own.is_some() && to == floor,
                    });
                    cutoff_after = to;
                }
            }
            if inp.options.allow_upgrades && !upgrade {
                edit.fields.push(FieldEdit {
                    field: "upgradeAllowed".into(),
                    from: json!(false),
                    to: json!(true),
                    restore: false,
                });
                upgrade_after = true;
            }
            if inp.kind == ArrKind::Radarr
                && inp.options.language_any
                && let Some(l) = language
            {
                let id = int(l, "id");
                let row_langs: BTreeSet<Lang> = rows.iter().map(|w| w.lang).collect();
                let fits = row_langs.len() == 1 && lang_of_id.get(&id).is_some_and(|x| row_langs.contains(x));
                if id != LANGUAGE_ANY && !fits {
                    let any = json!({ "id": LANGUAGE_ANY, "name": "Any" });
                    edit.fields.push(FieldEdit {
                        field: "language".into(),
                        from: l.clone(),
                        to: any.clone(),
                        restore: false,
                    });
                    language_after = Some(any);
                }
            }
        }
        // Put back what predatarr changed in a profile that no longer wants a language.
        for field in ["cutoffFormatScore", "upgradeAllowed", "language"] {
            let Some(r) = rec(field) else { continue };
            if will_score && !inp.remove {
                continue;
            }
            let current = match field {
                "cutoffFormatScore" => json!(cutoff),
                "upgradeAllowed" => json!(upgrade),
                _ => language.cloned().unwrap_or(Value::Null),
            };
            let same = match field {
                // Languages compare by id; the *arr may spell the name differently.
                "language" => int(&current, "id") == int(&r.after, "id"),
                _ => current == r.after,
            };
            if same {
                edit.fields.push(FieldEdit { field: field.into(), from: current, to: r.before.clone(), restore: true });
            } else {
                out.left.push(format!("{pname}: {field}"));
            }
            out.forget.push((pid, field.to_owned()));
        }
        for w in &rows {
            let scored_by = user_scores(w.lang);
            let score_before = managed.get(&w.lang).map_or(0, |(fid, _)| score_of(*fid));
            let score_after = desired.get(&w.lang).copied().unwrap_or(0);
            let lang_ok = match language_after.as_ref().map(|l| int(l, "id")) {
                None | Some(LANGUAGE_ANY) => true,
                Some(id) => lang_of_id.get(&id) == Some(&w.lang),
            };
            let scored = scored_by.is_some() || score_after > 0;
            out.rows.push(Row {
                profile_id: pid,
                profile_name: pname.clone(),
                items: w.items,
                language: w.lang.as_str().to_owned(),
                score_before,
                score_after,
                scored_by,
                cutoff_before: cutoff,
                cutoff_after,
                upgrade_allowed_before: upgrade,
                upgrade_allowed_after: upgrade_after,
                language_before: language_label(language),
                language_after: language_label(language_after.as_ref()),
                fixable_after: scored && upgrade_after && cutoff_after > 0 && lang_ok,
            });
        }
        if !edit.scores.is_empty() || !edit.fields.is_empty() {
            out.profiles.push(edit);
        }
    }
    // Wanted languages of profiles the *arr no longer has stay unlisted; records of them go.
    for r in inp.recorded {
        if !inp.profiles.iter().any(|p| int(p, "id") == r.profile_id) {
            out.forget.push((r.profile_id, r.field.clone()));
        }
    }
    out
}

/// `profile` with `edit` applied; only the fields the edit names change.
pub fn edited(profile: &Value, edit: &ProfileEdit) -> Value {
    let mut p = profile.clone();
    if let Some(items) = p.get_mut("formatItems").and_then(Value::as_array_mut) {
        for item in items {
            if let Some(e) =
                edit.scores.iter().find(|e| item.get("format").and_then(Value::as_i64) == Some(e.format_id))
            {
                item["score"] = json!(e.to);
            }
        }
    }
    for f in &edit.fields {
        p[f.field.as_str()] = f.to.clone();
    }
    p
}

/// Does `after` differ from `before` only where predatarr may write: the score of its own formats,
/// `cutoffFormatScore`, `upgradeAllowed` and `language`?
pub fn only_allowed_changes(before: &Value, after: &Value, own_formats: &BTreeSet<i64>) -> bool {
    let (Some(b), Some(a)) = (before.as_object(), after.as_object()) else { return false };
    if b.keys().ne(a.keys()) {
        return false;
    }
    b.iter().all(|(k, bv)| {
        let av = &a[k];
        match k.as_str() {
            "cutoffFormatScore" | "upgradeAllowed" | "language" => true,
            "formatItems" => {
                let (Some(bi), Some(ai)) = (bv.as_array(), av.as_array()) else { return false };
                bi.len() == ai.len()
                    && bi.iter().zip(ai).all(|(x, y)| {
                        let own = x.get("format").and_then(Value::as_i64).is_some_and(|f| own_formats.contains(&f));
                        let mut x = x.clone();
                        let mut y = y.clone();
                        if own {
                            x["score"] = Value::Null;
                            y["score"] = Value::Null;
                        }
                        x == y
                    })
            }
            _ => bv == av,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn langs() -> Vec<LanguageRef> {
        [(-2, "Original"), (-1, "Any"), (0, "Unknown"), (1, "English"), (4, "German"), (8, "Japanese")]
            .into_iter()
            .map(|(id, name)| LanguageRef { id, name: name.into() })
            .collect()
    }

    fn profile(id: i64, items: Value, language: Option<Value>) -> Value {
        let mut p = json!({
            "id": id, "name": format!("P{id}"), "upgradeAllowed": false, "cutoff": 7, "items": [],
            "minFormatScore": 0, "cutoffFormatScore": 0, "minUpgradeFormatScore": 1, "formatItems": items
        });
        if let Some(l) = language {
            p["language"] = l;
        }
        p
    }

    fn ours(id: i64, lang: i64, name: &str) -> Value {
        let mut f = format_resource(&LanguageRef { id: lang, name: name.into() });
        f["id"] = json!(id);
        f
    }

    const OPT: Options = Options { score: 1000, raise_cutoff: true, allow_upgrades: false, language_any: true };

    fn deu() -> Lang {
        Lang::parse("deu").unwrap()
    }

    fn run(profiles: &[Value], formats: &[Value], wanted: &[Wanted], recorded: &[Recorded], remove: bool) -> Plan {
        run_with(profiles, formats, wanted, &[], recorded, remove)
    }

    fn run_with(
        profiles: &[Value],
        formats: &[Value],
        wanted: &[Wanted],
        preferred: &[Preferred],
        recorded: &[Recorded],
        remove: bool,
    ) -> Plan {
        let languages = langs();
        plan(&Inputs {
            kind: ArrKind::Radarr,
            languages: &languages,
            profiles,
            formats,
            wanted,
            preferred,
            options: OPT,
            recorded,
            remove,
        })
    }

    #[test]
    fn a_new_language_gets_a_format_then_its_score_cutoff_and_any() {
        let wanted = [Wanted { profile_id: 1, lang: deu(), items: 12, rank: 0 }];
        let original = json!({ "id": -2, "name": "Original" });
        let profiles = [profile(1, json!([]), Some(original.clone())), profile(2, json!([]), Some(original.clone()))];
        // First pass: the format is created; the profile edits wait for its id.
        let p = run(&profiles, &[], &wanted, &[], false);
        assert_eq!(
            p.create,
            [NewFormat { lang: "deu".into(), arr_language_id: 4, name: "German Audio (predatarr)".into() }]
        );
        assert_eq!(p.profiles.len(), 1, "only the profile whose items want German");
        let fields: Vec<&str> = p.profiles[0].fields.iter().map(|f| f.field.as_str()).collect();
        assert_eq!(fields, ["cutoffFormatScore", "language"]);
        assert!(!p.rows[0].fixable_after, "upgrades stay off without the switch");
        // Second pass, the format in every profile at 0 (as the *arr does it).
        let item = json!([{ "format": 5, "name": "German Audio (predatarr)", "score": 0 }]);
        let profiles = [profile(1, item.clone(), Some(original.clone())), profile(2, item, Some(original))];
        let p = run(&profiles, &[ours(5, 4, "German")], &wanted, &[], false);
        assert!(p.create.is_empty());
        assert_eq!(
            p.profiles[0].scores,
            [ScoreEdit { format_id: 5, name: "German Audio (predatarr)".into(), from: 0, to: 1000 }]
        );
        let edited = edited(&profiles[0], &p.profiles[0]);
        assert_eq!(edited["formatItems"][0]["score"], 1000);
        assert_eq!(edited["cutoffFormatScore"], 1000);
        assert_eq!(edited["language"]["id"], -1);
        assert!(only_allowed_changes(&profiles[0], &edited, &BTreeSet::from([5])));
        assert_eq!(p.rows[0].language_before.as_deref(), Some("Original"));
        assert_eq!(p.rows[0].language_after.as_deref(), Some("Any"));
        assert_eq!(p.hash(), run(&profiles, &[ours(5, 4, "German")], &wanted, &[], false).hash());
    }

    #[test]
    fn a_users_format_is_left_to_score_and_never_touched() {
        let user = json!({ "id": 9, "name": "German DL", "specifications": [{ "implementation": "LanguageSpecification",
            "negate": false, "required": false, "fields": [{ "name": "value", "value": 4 }] }] });
        let items = json!([{ "format": 9, "score": 50 }, { "format": 5, "score": 1000 }]);
        let wanted = [Wanted { profile_id: 1, lang: deu(), items: 3, rank: 0 }];
        let p = run(&[profile(1, items, None)], &[user, ours(5, 4, "German")], &wanted, &[], false);
        assert_eq!(p.rows[0].scored_by.as_deref(), Some("German DL"));
        assert_eq!(p.profiles[0].scores[0].to, 0, "no score on top of the user's");
        assert!(p.profiles[0].fields.is_empty(), "nothing scores through predatarr, so nothing else changes");
        assert!(!p.rows[0].fixable_after, "the user's profile still has upgrades off");
    }

    #[test]
    fn managed_means_its_name_and_its_one_spec() {
        let l = langs();
        assert_eq!(managed_language(&ours(5, 4, "German"), &l), Some(4));
        let mut renamed = ours(5, 4, "German");
        renamed["name"] = json!("Deutsch (predatarr)");
        assert_eq!(managed_language(&renamed, &l), None);
        let mut wrong = ours(5, 4, "German");
        wrong["specifications"][0]["fields"][0]["value"] = json!(1);
        assert_eq!(managed_language(&wrong, &l), None, "named German, matches English");
        let mut two = ours(5, 4, "German");
        let spec = two["specifications"][0].clone();
        two["specifications"].as_array_mut().unwrap().push(spec);
        assert_eq!(managed_language(&two, &l), None);
        let mut negated = ours(5, 4, "German");
        negated["specifications"][0]["negate"] = json!(true);
        assert_eq!(managed_language(&negated, &l), None);
        // A clash: the user's format has predatarr's name; the language is skipped, not taken over.
        let p = run(
            &[profile(1, json!([]), None)],
            &[wrong],
            &[Wanted { profile_id: 1, lang: deu(), items: 1, rank: 0 }],
            &[],
            false,
        );
        assert!(p.create.is_empty());
        assert_eq!(p.unmanaged, ["German Audio (predatarr)"]);
        assert!(p.skipped[0].contains("did not make"), "{:?}", p.skipped);
    }

    #[test]
    fn nobody_wanting_it_deletes_the_format_and_puts_the_cutoff_back() {
        let items = json!([{ "format": 5, "score": 1000 }]);
        let mut p1 = profile(1, items, Some(json!({ "id": -1, "name": "Any" })));
        p1["cutoffFormatScore"] = json!(1000);
        let recorded = [
            Recorded { profile_id: 1, field: "cutoffFormatScore".into(), before: json!(0), after: json!(1000) },
            Recorded {
                profile_id: 1,
                field: "language".into(),
                before: json!({ "id": -2, "name": "Original" }),
                after: json!({ "id": -1, "name": "Any" }),
            },
        ];
        let p = run(std::slice::from_ref(&p1), &[ours(5, 4, "German")], &[], &recorded, false);
        assert_eq!(p.delete, [(5, "German Audio (predatarr)".to_owned())]);
        let restores: Vec<(&str, &Value)> = p.profiles[0].fields.iter().map(|f| (f.field.as_str(), &f.to)).collect();
        assert_eq!(
            restores,
            [("cutoffFormatScore", &json!(0)), ("language", &json!({ "id": -2, "name": "Original" }))]
        );
        assert!(p.profiles[0].scores.is_empty(), "the deleted format leaves the profiles by itself");
        assert_eq!(p.forget.len(), 2);
        // Someone changed the cutoff since: it stays, the record goes.
        p1["cutoffFormatScore"] = json!(400);
        let p = run(&[p1], &[ours(5, 4, "German")], &[], &recorded, false);
        assert_eq!(p.left, ["P1: cutoffFormatScore"]);
        assert!(p.profiles[0].fields.iter().all(|f| f.field != "cutoffFormatScore"));
    }

    #[test]
    fn remove_takes_everything_back_even_while_wanted() {
        let items = json!([{ "format": 5, "score": 1000 }]);
        let mut p1 = profile(1, items, None);
        p1["cutoffFormatScore"] = json!(1000);
        let recorded =
            [Recorded { profile_id: 1, field: "cutoffFormatScore".into(), before: json!(0), after: json!(1000) }];
        let wanted = [Wanted { profile_id: 1, lang: deu(), items: 3, rank: 0 }];
        let p = run(&[p1], &[ours(5, 4, "German")], &wanted, &recorded, true);
        assert_eq!(p.delete.len(), 1);
        assert_eq!(p.profiles[0].fields[0].to, json!(0));
        assert!(p.create.is_empty());
    }

    #[test]
    fn only_allowed_changes_refuses_anything_else() {
        let before = profile(1, json!([{ "format": 5, "score": 0 }, { "format": 9, "score": 50 }]), None);
        let own = BTreeSet::from([5]);
        let mut after = before.clone();
        after["formatItems"][0]["score"] = json!(1000);
        after["cutoffFormatScore"] = json!(1000);
        assert!(only_allowed_changes(&before, &after, &own));
        let mut other = after.clone();
        other["formatItems"][1]["score"] = json!(0);
        assert!(!only_allowed_changes(&before, &other, &own), "a user format's score");
        let mut name = after.clone();
        name["name"] = json!("x");
        assert!(!only_allowed_changes(&before, &name, &own));
        let mut extra = after;
        extra["minFormatScore"] = json!(5);
        assert!(!only_allowed_changes(&before, &extra, &own));
    }

    fn eng() -> Lang {
        Lang::parse("eng").unwrap()
    }

    fn set(all: bool, langs: &[Lang]) -> AudioSet {
        AudioSet { all, langs: langs.to_vec() }
    }

    #[test]
    fn a_language_enough_alone_outranks_one_wanted_only_together() {
        let fra = Lang::parse("fra").unwrap();
        // German + English, German, English: German alone beats English alone.
        let dual_first = [set(true, &[deu(), eng()]), set(false, &[deu()]), set(false, &[eng()])];
        assert_eq!(ranks(&dual_first), [(deu(), 0), (eng(), 1)]);
        // Within upgrade_until 2 English is wanted only beside German: still below it.
        assert_eq!(ranks(&dual_first[..2]), [(deu(), 0), (eng(), 1)]);
        assert_eq!(ranks(&[set(false, &[eng()]), set(false, &[deu()])]), [(eng(), 0), (deu(), 1)]);
        assert_eq!(ranks(&[set(false, &[deu(), fra]), set(false, &[eng()])]), [(deu(), 0), (fra, 0), (eng(), 1)]);
        assert_eq!(ranks(&dual_first[..1]), [(deu(), 0), (eng(), 0)], "only together: equal");
        assert_eq!(ranks(&[set(true, &[deu()])]), [(deu(), 0)], "all_of of one is enough alone");
        assert_eq!([0, 1, 2, 3, 40].map(|r| rank_score(1000, r)), [1000, 100, 10, 1, 1]);
    }

    /// Both languages at 1000, cutoff raised from 0 to 1000 earlier.
    fn both_at_1000(cutoff: i64) -> (Value, [Value; 2]) {
        let items = json!([{ "format": 5, "score": 1000 }, { "format": 6, "score": 1000 }]);
        let mut p = profile(1, items, Some(json!({ "id": -1, "name": "Any" })));
        p["upgradeAllowed"] = json!(true);
        p["cutoffFormatScore"] = json!(cutoff);
        (p, [ours(5, 4, "German"), ours(6, 1, "English")])
    }

    fn ranked(profile_id: i64) -> [Wanted; 2] {
        [Wanted { profile_id, lang: eng(), items: 4, rank: 1 }, Wanted { profile_id, lang: deu(), items: 4, rank: 0 }]
    }

    #[test]
    fn scores_follow_the_targets_ranks_and_the_cutoff_its_weakest_preferred_alternative() {
        let (p1, formats) = both_at_1000(1000);
        let raised =
            [Recorded { profile_id: 1, field: "cutoffFormatScore".into(), before: json!(0), after: json!(1000) }];
        // upgrade_until 2: German + English (1100) or German (1000) is enough, English alone (100) is not.
        let preferred =
            [Preferred { profile_id: 1, alternatives: vec![set(true, &[deu(), eng()]), set(false, &[deu()])] }];
        let p = run_with(std::slice::from_ref(&p1), &formats, &ranked(1), &preferred, &raised, false);
        assert_eq!(
            p.profiles[0].scores,
            [ScoreEdit { format_id: 6, name: "English Audio (predatarr)".into(), from: 1000, to: 100 }]
        );
        assert!(p.profiles[0].fields.is_empty(), "the cutoff is already 1000");
        let row = |l: &str| p.rows.iter().find(|r| r.language == l).unwrap();
        assert_eq!((row("deu").score_after, row("eng").score_after), (1000, 100));
        assert_eq!(row("eng").cutoff_after, 1000);
        // upgrade_until 3 takes English alone too: predatarr's own raise comes down to 100.
        let preferred = [Preferred {
            profile_id: 1,
            alternatives: vec![set(true, &[deu(), eng()]), set(false, &[deu()]), set(false, &[eng()])],
        }];
        let p = run_with(std::slice::from_ref(&p1), &formats, &ranked(1), &preferred, &raised, false);
        assert_eq!(
            p.profiles[0].fields,
            [FieldEdit { field: "cutoffFormatScore".into(), from: json!(1000), to: json!(100), restore: false }]
        );
        // The user's own 1000 is never lowered.
        let p = run_with(std::slice::from_ref(&p1), &formats, &ranked(1), &preferred, &[], false);
        assert!(p.profiles[0].fields.is_empty(), "{:?}", p.profiles[0].fields);
        // A profile at 0: raised to the weakest preferred alternative.
        let (p0, _) = both_at_1000(0);
        let p = run_with(&[p0], &formats, &ranked(1), &preferred[..], &[], false);
        assert_eq!(p.profiles[0].fields[0].to, json!(100));
    }

    #[test]
    fn of_two_targets_on_a_profile_the_higher_cutoff_wins() {
        let (p1, formats) = both_at_1000(0);
        let preferred = [
            Preferred { profile_id: 1, alternatives: vec![set(false, &[deu()]), set(false, &[eng()])] },
            Preferred { profile_id: 1, alternatives: vec![set(true, &[deu(), eng()])] },
        ];
        let p = run_with(&[p1], &formats, &ranked(1), &preferred, &[], false);
        assert_eq!(p.profiles[0].fields[0].to, json!(1100), "the second target wants both");
    }
}
