//! Radarr's extra-file import (docs/specs/arr-extra-files.md): one person-approved write that
//! turns on "Import Extra Files" and makes sure a subtitle extension is listed. Pure helpers here;
//! `super::extra_files_fix` and `super::extra_files_undo` write.

use serde_json::Value;

use crate::lang::SUBTITLE_EXTENSIONS;

pub const FEATURE: &str = "extra_files";
pub const OBJECT: &str = "mediamanagement";
/// The one extension predatarr adds: what Bazarr writes.
const ADD: &str = "srt";
/// The *arr keeps the list in one text field; a longer one is not ours to extend.
const MAX_LIST: usize = 1000;

/// The two fields as they are, or as the fix leaves them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct Fields {
    pub import_extra_files: bool,
    pub extra_file_extensions: String,
}

impl Fields {
    pub fn of(mm: &Value) -> Self {
        Self {
            import_extra_files: mm.get("importExtraFiles").and_then(Value::as_bool).unwrap_or(false),
            extra_file_extensions: mm.get("extraFileExtensions").and_then(Value::as_str).unwrap_or("").to_owned(),
        }
    }

    /// Does predatarr see external subtitles with these? Same test as the preflight's.
    pub fn ok(&self) -> bool {
        self.import_extra_files && lists_subtitles(&self.extra_file_extensions)
    }
}

fn lists_subtitles(list: &str) -> bool {
    list.split(',')
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .any(|e| SUBTITLE_EXTENSIONS.contains(&e.as_str()))
}

/// What the fix sets: the switch on, `srt` appended when no subtitle extension is listed. `None`
/// when nothing needs to change, or the list is too long to extend.
pub fn fixed(now: &Fields) -> Option<Fields> {
    if now.ok() {
        return None;
    }
    let mut list = now.extra_file_extensions.trim().trim_end_matches(',').to_owned();
    if !lists_subtitles(&list) {
        if !list.is_empty() {
            list.push(',');
        }
        list.push_str(ADD);
    }
    (list.len() <= MAX_LIST).then_some(Fields { import_extra_files: true, extra_file_extensions: list })
}

/// `mm` with the two fields set to `to`, nothing else changed.
pub fn with(mm: &Value, to: &Fields) -> Value {
    let mut out = mm.clone();
    out["importExtraFiles"] = Value::Bool(to.import_extra_files);
    out["extraFileExtensions"] = Value::String(to.extra_file_extensions.clone());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(on: bool, list: &str) -> Fields {
        Fields { import_extra_files: on, extra_file_extensions: list.into() }
    }

    #[test]
    fn the_fix_turns_it_on_and_adds_srt_only_when_needed() {
        // Radarr's defaults (probe): off, "srt".
        assert_eq!(fixed(&f(false, "srt")), Some(f(true, "srt")));
        assert_eq!(fixed(&f(false, "")), Some(f(true, "srt")));
        assert_eq!(fixed(&f(true, "nfo")), Some(f(true, "nfo,srt")));
        assert_eq!(fixed(&f(true, "nfo, txt,")), Some(f(true, "nfo, txt,srt")));
        assert_eq!(fixed(&f(false, ".SRT")), Some(f(true, ".SRT")), "a dotted, upper-case srt counts");
        assert_eq!(fixed(&f(false, "ass")), Some(f(true, "ass")));
        assert_eq!(fixed(&f(true, "srt,ass")), None, "already right");
        assert_eq!(fixed(&f(true, &"x,".repeat(600))), None, "too long to extend");
    }

    #[test]
    fn only_the_two_fields_change() {
        let mm = json!({ "id": 1, "importExtraFiles": false, "extraFileExtensions": "srt", "minimumFreeSpaceWhenImporting": 100 });
        let out = with(&mm, &f(true, "srt"));
        assert_eq!(out["importExtraFiles"], true);
        assert_eq!(out["minimumFreeSpaceWhenImporting"], 100);
        assert_eq!(out.as_object().unwrap().len(), 4);
    }
}
