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

/// utoipa names an operation after the handler function, and the generated web types key on that
/// name: two handlers called the same give one of them the other's answer type, with no error here.
#[test]
fn operation_ids_are_unique() {
    let doc = serde_json::to_value(predatarr::http::openapi()).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut dupes = Vec::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for op in item.as_object().unwrap().values() {
            if let Some(id) = op["operationId"].as_str()
                && !seen.insert(id.to_owned())
            {
                dupes.push(format!("{id} at {path}"));
            }
        }
    }
    assert!(dupes.is_empty(), "handlers share an operation id: {dupes:?}");
}

/// utoipa names schemas after the Rust type and silently keeps only one of two
/// same-named types, so a collision corrupts the document without any error.
#[test]
fn schema_type_names_are_unique() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut seen: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut dupes = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        let mut pending = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with("#[derive(") && line.contains("ToSchema") {
                pending = true;
            } else if pending
                && let Some(rest) = line.strip_prefix("pub struct ").or_else(|| line.strip_prefix("pub enum "))
            {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                let here = f.display().to_string();
                if let Some(prev) = seen.insert(name.clone(), here.clone()) {
                    dupes.push(format!("{name}: {prev} and {here}"));
                }
                pending = false;
            } else if !line.starts_with("#[") && !line.starts_with("///") && !line.is_empty() {
                pending = false;
            }
        }
    }
    assert!(seen.len() > 30, "the scan found too few schemas: {}", seen.len());
    assert!(dupes.is_empty(), "duplicate ToSchema type names:\n{}", dupes.join("\n"));
}

/// Request bodies go through `ApiJson`: plain axum `Json` answers a bad body with a
/// text/plain 422 that names serde's view of the schema instead of the JSON error envelope.
#[test]
fn request_bodies_use_api_json() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/http/routes");
    let mut bad = Vec::new();
    let mut scanned = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        scanned += 1;
        for (n, line) in std::fs::read_to_string(&p).unwrap().lines().enumerate() {
            let t = line.trim_start();
            if t.starts_with("Json(") && t.contains("): Json<") {
                bad.push(format!("{}:{}: {}", p.display(), n + 1, t));
            }
        }
    }
    assert!(scanned > 30, "the scan found too few route files: {scanned}");
    assert!(bad.is_empty(), "use ApiJson for request bodies:\n{}", bad.join("\n"));
}
