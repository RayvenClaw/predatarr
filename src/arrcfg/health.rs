//! The *arr's health list (docs/specs/arr-health.md): read-only. What it says, validated, and
//! what each check breaks for predatarr.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

const MAX_ITEMS: usize = 50;
const MAX_MESSAGE: usize = 500;
const MAX_WIKI: usize = 300;
const WIKI: &str = "https://wiki.servarr.com/";
/// The check whose presence means the *arr cannot search automatically at all.
pub const SEARCH_CHECK: &str = "IndexerSearchCheck";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HealthItem {
    pub source: String,
    /// `notice`, `warning` or `error`.
    #[serde(rename = "type")]
    pub kind: String,
    pub message: String,
    pub wiki_url: Option<String>,
}

/// What a failing check breaks for predatarr: `search`, `download`, `import` or `other`.
pub fn affects(source: &str) -> &'static str {
    match source {
        "IndexerSearchCheck"
        | "IndexerRssCheck"
        | "IndexerStatusCheck"
        | "IndexerLongTermStatusCheck"
        | "IndexerJackettAllCheck" => "search",
        "DownloadClientCheck"
        | "DownloadClientStatusCheck"
        | "DownloadClientRootFolderCheck"
        | "DownloadClientRemovesCompletedDownloadsCheck"
        | "DownloadClientSortingCheck" => "download",
        "RootFolderCheck" | "ImportMechanismCheck" | "RemotePathMappingCheck" | "MountCheck" => "import",
        _ => "other",
    }
}

/// The *arr's answer, validated: odd sources dropped, unknown types made warnings, text cut and
/// cleaned, only wiki links kept.
pub fn validate(raw: &[Value]) -> Vec<HealthItem> {
    raw.iter()
        .filter_map(|v| {
            let source = v.get("source")?.as_str()?;
            if source.is_empty() || source.len() > 64 || !source.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return None;
            }
            let kind = v
                .get("type")
                .and_then(Value::as_str)
                .filter(|t| matches!(*t, "notice" | "warning" | "error"))
                .unwrap_or("warning");
            let message: String = v
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_MESSAGE)
                .collect();
            let wiki_url = v
                .get("wikiUrl")
                .and_then(Value::as_str)
                .filter(|u| u.starts_with(WIKI) && u.len() <= MAX_WIKI && !u.chars().any(char::is_whitespace))
                .map(str::to_owned);
            Some(HealthItem { source: source.to_owned(), kind: kind.to_owned(), message, wiki_url })
        })
        .take(MAX_ITEMS)
        .collect()
}

/// Does the list say the *arr cannot search automatically?
pub fn cannot_search(items: &[HealthItem]) -> bool {
    items.iter().any(|i| i.source == SEARCH_CHECK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validation_keeps_what_is_safe_to_show() {
        // As the probe recorded it, plus what must not get through.
        let raw = vec![
            json!({ "source": "IndexerSearchCheck", "type": "warning", "message": "No indexers available with Automatic Search enabled, Radarr will not provide any automatic search results",
                    "wikiUrl": "https://wiki.servarr.com/radarr/system#no-indexers-available-with-automatic-search-enabled" }),
            json!({ "source": "Bad Source!", "type": "error", "message": "x" }),
            json!({ "source": "UpdateCheck", "type": "ok?", "message": "line\none\u{7}", "wikiUrl": "javascript:alert(1)" }),
            json!({ "source": "RootFolderCheck", "type": "error", "message": "m".repeat(900), "wikiUrl": "https://evil.example/" }),
        ];
        let items = validate(&raw);
        assert_eq!(items.len(), 3);
        assert!(items[0].wiki_url.is_some());
        assert_eq!(
            (items[1].kind.as_str(), items[1].message.as_str(), items[1].wiki_url.as_deref()),
            ("warning", "lineone", None)
        );
        assert_eq!((items[2].message.len(), items[2].wiki_url.as_deref()), (500, None));
        assert!(cannot_search(&items));
        assert!(!cannot_search(&items[1..]));
        let many: Vec<Value> = (0..60).map(|_| json!({ "source": "X", "type": "notice", "message": "" })).collect();
        assert_eq!(validate(&many).len(), 50);
    }

    #[test]
    fn checks_map_to_what_they_break() {
        assert_eq!(affects("IndexerRssCheck"), "search");
        assert_eq!(affects("DownloadClientStatusCheck"), "download");
        assert_eq!(affects("RootFolderCheck"), "import");
        assert_eq!(affects("UpdateCheck"), "other");
    }
}
