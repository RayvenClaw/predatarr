//! "Propers and Repacks" in the *arr's Media Management: one person-approved write that sets it to
//! "Do not Prefer", so a first release in the wanted language may replace a PROPER or REPACK file
//! (the `file_revision` and `propers_preferred` warnings). Pure helpers here;
//! `super::propers_fix` and `super::propers_undo` write.

use serde_json::Value;

pub const FEATURE: &str = "propers";
pub const OBJECT: &str = "mediamanagement";
pub const FIELD: &str = "downloadPropersAndRepacks";
const OFF: &str = "doNotPrefer";
/// What the *arr accepts; anything else is not ours to overwrite or restore.
const VALUES: [&str; 3] = ["preferAndUpgrade", "doNotUpgrade", OFF];

/// The setting as the *arr reports it; `None` when it does not say, or says something new.
pub fn of(mm: &Value) -> Option<String> {
    mm.get(FIELD).and_then(Value::as_str).filter(|v| VALUES.contains(v)).map(str::to_owned)
}

/// What the fix sets; `None` when it already is "Do not Prefer", or the *arr does not say.
pub fn fixed(now: Option<&str>) -> Option<&'static str> {
    now.filter(|v| VALUES.contains(v) && *v != OFF).map(|_| OFF)
}

/// Whether `value` is one the *arr accepts (an undo restores only those).
pub fn valid(value: &str) -> bool {
    VALUES.contains(&value)
}

/// `mm` with the setting set to `to`, nothing else changed.
pub fn with(mm: &Value, to: &str) -> Value {
    let mut out = mm.clone();
    out[FIELD] = Value::String(to.to_owned());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_preferring_setting_is_fixed() {
        assert_eq!(fixed(Some("preferAndUpgrade")), Some("doNotPrefer"));
        assert_eq!(fixed(Some("doNotUpgrade")), Some("doNotPrefer"));
        assert_eq!(fixed(Some("doNotPrefer")), None, "already right");
        assert_eq!(fixed(Some("somethingNew")), None, "not ours to overwrite");
        assert_eq!(fixed(None), None, "the *arr does not say");
    }

    #[test]
    fn reads_only_known_values_and_changes_only_the_field() {
        let mm =
            json!({ "id": 1, "downloadPropersAndRepacks": "preferAndUpgrade", "minimumFreeSpaceWhenImporting": 100 });
        assert_eq!(of(&mm).as_deref(), Some("preferAndUpgrade"));
        assert_eq!(of(&json!({ "downloadPropersAndRepacks": "x" })), None);
        assert_eq!(of(&json!({})), None);
        let out = with(&mm, "doNotPrefer");
        assert_eq!(out["downloadPropersAndRepacks"], "doNotPrefer");
        assert_eq!(out["minimumFreeSpaceWhenImporting"], 100);
        assert_eq!(out.as_object().unwrap().len(), 3);
        assert!(valid("doNotUpgrade") && !valid("x"));
    }
}
