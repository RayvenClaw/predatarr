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

/// Does the list say no download client works? `DownloadClientStatusCheck` is an error only when
/// every client is backed off after failures (a warning names the failing ones among others), and
/// `DownloadClientCheck` says "No download client is available" when none is enabled. Its other
/// error, "Unable to communicate with <client>", names one client and says nothing of the rest, so
/// it does not count.
pub fn cannot_download(items: &[HealthItem]) -> bool {
    items.iter().any(|i| {
        (i.source == "DownloadClientStatusCheck" && i.kind == "error")
            || (i.source == "DownloadClientCheck" && i.message.to_ascii_lowercase().contains("no download client"))
    })
}

/// Does the list say the *arr cannot import what it grabs? A root folder, mount or remote path
/// mapping check of type `error`, or any `ImportMechanismCheck` (completed download handling off,
/// or a download folder the *arr cannot see).
pub fn cannot_import(items: &[HealthItem]) -> bool {
    items.iter().any(|i| match i.source.as_str() {
        "RootFolderCheck" | "MountCheck" | "RemotePathMappingCheck" => i.kind == "error",
        "ImportMechanismCheck" => true,
        _ => false,
    })
}

/// Why the hunt sends no automatic search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateReason {
    /// The *arr says no indexer can search.
    Indexers,
    /// The *arr says no download client works.
    DownloadClient,
    /// The *arr says it cannot import.
    Import,
    /// The linked download client is paused.
    ClientPaused,
    /// The linked download client is out of disk space.
    ClientDiskFull,
}

impl GateReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Indexers => "indexers",
            Self::DownloadClient => "download_client",
            Self::Import => "import",
            Self::ClientPaused => "client_paused",
            Self::ClientDiskFull => "client_disk_full",
        }
    }
}

/// The linked download client's last fresh reading holds automatic searches back (with
/// `client_gate`): it is paused or out of disk space (queue-automation §5.10).
pub fn client_holds(instance_id: i64, settings: &crate::settings::InstanceSettings, now: i64) -> Option<GateReason> {
    if !settings.client_gate {
        return None;
    }
    match crate::sendto::queue::holding(instance_id, now)? {
        "paused" => Some(GateReason::ClientPaused),
        _ => Some(GateReason::ClientDiskFull),
    }
}

/// The reason the list holds automatic searches back under the instance's settings, if any.
pub fn gate(items: &[HealthItem], settings: &crate::settings::InstanceSettings) -> Option<GateReason> {
    if settings.health_gate && cannot_search(items) {
        Some(GateReason::Indexers)
    } else if settings.download_client_gate && cannot_download(items) {
        Some(GateReason::DownloadClient)
    } else if settings.import_gate && cannot_import(items) {
        Some(GateReason::Import)
    } else {
        None
    }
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
    fn only_a_list_with_no_working_download_client_gates() {
        let item = |source: &str, kind: &str, message: &str| HealthItem {
            source: source.into(),
            kind: kind.into(),
            message: message.into(),
            wiki_url: None,
        };
        // As the *arr words them (not probed against a real one: see docs/specs/arr-health.md §4).
        assert!(cannot_download(&[item("DownloadClientCheck", "error", "No download client is available")]));
        assert!(cannot_download(&[item(
            "DownloadClientStatusCheck",
            "error",
            "All download clients are unavailable due to failures"
        )]));
        assert!(!cannot_download(&[item(
            "DownloadClientStatusCheck",
            "warning",
            "Download clients are unavailable due to failures: SAB"
        )]));
        assert!(!cannot_download(&[item("DownloadClientCheck", "error", "Unable to communicate with SAB")]));
        assert!(!cannot_download(&[item("RootFolderCheck", "error", "Missing root folder")]));

        let down = [item("DownloadClientCheck", "error", "No download client is available")];
        let on = crate::settings::InstanceSettings::default();
        assert_eq!(gate(&down, &on), Some(GateReason::DownloadClient));
        let off = on.patched(&serde_json::json!({ "download_client_gate": false })).unwrap();
        assert_eq!(gate(&down, &off), None);
        // Indexers come first when both apply.
        let both = [item(SEARCH_CHECK, "warning", "x"), down[0].clone()];
        assert_eq!(gate(&both, &on), Some(GateReason::Indexers));
    }

    #[test]
    fn only_an_import_failure_gates_and_only_when_switched_on() {
        let item = |source: &str, kind: &str| HealthItem {
            source: source.into(),
            kind: kind.into(),
            message: "m".into(),
            wiki_url: None,
        };
        assert!(cannot_import(&[item("RootFolderCheck", "error")]));
        assert!(cannot_import(&[item("MountCheck", "error")]));
        assert!(cannot_import(&[item("RemotePathMappingCheck", "error")]));
        assert!(cannot_import(&[item("ImportMechanismCheck", "warning")]));
        assert!(!cannot_import(&[item("RootFolderCheck", "warning")]), "a warning is not a failure");
        assert!(!cannot_import(&[item("UpdateCheck", "error")]));

        let root = [item("RootFolderCheck", "error")];
        let default = crate::settings::InstanceSettings::default();
        assert_eq!(gate(&root, &default), None, "off by default");
        let on = default.patched(&serde_json::json!({ "import_gate": true })).unwrap();
        assert_eq!(gate(&root, &on), Some(GateReason::Import));
        assert_eq!(GateReason::Import.as_str(), "import");
        // The other gates come first.
        let both = [item(SEARCH_CHECK, "warning"), root[0].clone()];
        assert_eq!(gate(&both, &on), Some(GateReason::Indexers));
    }

    #[test]
    fn checks_map_to_what_they_break() {
        assert_eq!(affects("IndexerRssCheck"), "search");
        assert_eq!(affects("DownloadClientStatusCheck"), "download");
        assert_eq!(affects("RootFolderCheck"), "import");
        assert_eq!(affects("UpdateCheck"), "other");
    }
}
