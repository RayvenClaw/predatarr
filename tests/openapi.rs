//! The committed web/src/api/openapi.json must match the server (SPEC §9.1).
//! Regenerate with:
//!   docker compose run --rm dev sh -c 'cargo run -q -- openapi > web/src/api/openapi.json'

#[test]
fn committed_openapi_document_matches_the_server() {
    let committed = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/web/src/api/openapi.json"))
        .expect("web/src/api/openapi.json is missing");
    let committed: serde_json::Value = serde_json::from_str(&committed).unwrap();
    let live = serde_json::to_value(predatarr::http::openapi()).unwrap();
    assert!(
        committed == live,
        "web/src/api/openapi.json is stale; regenerate it: \
         docker compose run --rm dev sh -c 'cargo run -q -- openapi > web/src/api/openapi.json'"
    );
}
