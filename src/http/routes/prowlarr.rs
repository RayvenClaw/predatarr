//! `/prowlarr/inventory`: read Prowlarr's indexer list once, to see what can move to predatarr
//! (docs/specs/indexer-proxy.md §11). Read-only; the key is used for this one request and never
//! stored or logged. Prowlarr masks the indexers' own API keys, so nothing here carries a key.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use reqwest::header::ACCEPT;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use super::instances::{url_error, validate_key};
use crate::arr::validate_base_url;
use crate::db::indexers as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};

const CAP: usize = 4 * 1024 * 1024;
const MAX_INDEXERS: usize = 2000;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InventoryIn {
    /// Prowlarr's address, e.g. `http://prowlarr:9696`.
    pub url: String,
    /// Prowlarr's API key. Used once, never stored.
    pub api_key: String,
    #[serde(default)]
    pub allow_http: bool,
}

#[derive(Serialize, ToSchema)]
pub struct InventoryItem {
    pub name: String,
    /// Prowlarr's implementation: `Newznab`, `Torznab`, `Cardigann` or a native name.
    pub implementation: String,
    /// `usenet` or `torrent`.
    pub protocol: String,
    /// A generic Newznab/Torznab indexer predatarr can proxy once you give it the API key.
    pub portable: bool,
    /// Why it can't move: `cardigann`, `rss` or `native`.
    pub reason: Option<String>,
    pub base_url: Option<String>,
    pub api_path: Option<String>,
    /// Prowlarr has it switched on.
    pub enabled: bool,
    /// predatarr already has an indexer with this name.
    pub already_added: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Inventory {
    pub items: Vec<InventoryItem>,
    pub portable: usize,
    pub blocked: usize,
}

fn failure(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, code, message)
}

fn field<'a>(item: &'a Value, name: &str) -> Option<&'a Value> {
    item.get("fields")?.as_array()?.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(name))?.get("value")
}

/// One Prowlarr indexer resource, classified.
pub fn classify(item: &Value, existing: &[String]) -> Option<InventoryItem> {
    let name = item.get("name")?.as_str()?.chars().take(64).collect::<String>();
    let implementation = item.get("implementation")?.as_str()?.to_owned();
    let protocol = if item.get("protocol").and_then(Value::as_str) == Some("usenet") { "usenet" } else { "torrent" };
    let (portable, reason) = match implementation.as_str() {
        "Newznab" | "Torznab" => (true, None),
        "Cardigann" => (false, Some("cardigann")),
        "TorrentRssIndexer" => (false, Some("rss")),
        _ => (false, Some("native")),
    };
    let text = |n: &str| field(item, n).and_then(Value::as_str).filter(|s| s.len() <= 512).map(str::to_owned);
    let base_url = if portable { text("baseUrl") } else { None };
    let api_path = if portable { text("apiPath").or_else(|| Some("/api".to_owned())) } else { None };
    Some(InventoryItem {
        already_added: existing.iter().any(|e| e.eq_ignore_ascii_case(&name)),
        name,
        implementation,
        protocol: protocol.to_owned(),
        portable,
        reason: reason.map(str::to_owned),
        base_url,
        api_path,
        enabled: item.get("enable").and_then(Value::as_bool).unwrap_or(true),
    })
}

/// List Prowlarr's indexers and say which ones predatarr can proxy. Nothing is stored or changed,
/// in Prowlarr or here.
#[utoipa::path(
    post, path = "/api/v1/prowlarr/inventory", tag = "indexers", request_body = InventoryIn,
    responses((status = 200, body = Inventory), (status = 400, body = ErrorBody), (status = 502, body = ErrorBody)),
)]
pub async fn inventory(
    State(st): State<AppState>,
    principal: Principal,
    ApiJson(req): ApiJson<InventoryIn>,
) -> Result<Json<Inventory>, ApiError> {
    let url = validate_base_url(&req.url, req.allow_http).map_err(url_error)?;
    validate_key(&req.api_key)?;
    let endpoint = format!("{}/api/v1/indexer", url.as_str().trim_end_matches('/'));
    let mut resp = st
        .http
        .reqwest()
        .get(endpoint)
        .header("X-Api-Key", &req.api_key)
        .header(ACCEPT, "application/json")
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(|_| failure("prowlarr_unreachable", "predatarr could not reach Prowlarr."))?;
    match resp.status().as_u16() {
        200 => {}
        401 | 403 => return Err(failure("prowlarr_auth_failed", "Prowlarr rejected the API key.")),
        _ => return Err(failure("prowlarr_error", "Prowlarr answered with an error.")),
    }
    let mut body = Vec::new();
    while let Some(chunk) =
        resp.chunk().await.map_err(|_| failure("prowlarr_unreachable", "predatarr could not reach Prowlarr."))?
    {
        if body.len() + chunk.len() > CAP {
            return Err(failure("prowlarr_response_too_large", "Prowlarr's answer is too large."));
        }
        body.extend_from_slice(&chunk);
    }
    let list: Vec<Value> = serde_json::from_slice(&body)
        .ok()
        .filter(|l: &Vec<Value>| l.len() <= MAX_INDEXERS)
        .ok_or_else(|| failure("prowlarr_invalid_response", "That does not look like Prowlarr's indexer list."))?;
    let existing: Vec<String> = db::list(&st.db).await?.into_iter().map(|i| i.name).collect();
    let mut items: Vec<InventoryItem> = list.iter().filter_map(|i| classify(i, &existing)).collect();
    items.sort_by(|a, b| b.portable.cmp(&a.portable).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let portable = items.iter().filter(|i| i.portable).count();
    crate::db::auth::audit(
        &st.db,
        crate::now(),
        &principal.actor(),
        "prowlarr_inventory",
        None,
        serde_json::json!({ "indexers": items.len(), "portable": portable }),
    )
    .await?;
    Ok(Json(Inventory { blocked: items.len() - portable, portable, items }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_generic_newznab_and_torznab_move() {
        let nzb = json!({ "name": "NZBdemo", "implementation": "Newznab", "protocol": "usenet", "enable": true,
            "fields": [{ "name": "baseUrl", "value": "https://api.nzbdemo.test" }, { "name": "apiPath", "value": "/api" },
                       { "name": "apiKey", "value": "********" }] });
        let i = classify(&nzb, &["nzbdemo".to_owned()]).unwrap();
        assert!(i.portable && i.already_added);
        assert_eq!(
            (i.base_url.as_deref(), i.api_path.as_deref(), i.protocol.as_str()),
            (Some("https://api.nzbdemo.test"), Some("/api"), "usenet")
        );
        for (implementation, reason) in
            [("Cardigann", "cardigann"), ("BroadcastheNet", "native"), ("TorrentRssIndexer", "rss")]
        {
            let x = classify(
                &json!({ "name": "T", "implementation": implementation, "protocol": "torrent", "fields": [] }),
                &[],
            )
            .unwrap();
            assert!(!x.portable && x.base_url.is_none(), "{implementation}");
            assert_eq!(x.reason.as_deref(), Some(reason));
        }
        assert!(classify(&json!({ "implementation": "Newznab" }), &[]).is_none(), "no name, no entry");
    }
}
