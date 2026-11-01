//! Writes web/src/api/schema.d.ts from the committed web/src/api/openapi.json (SPEC §9.1). The test
//! `tests/schema_types.rs` fails when the two drift apart.
//!
//!   docker compose run --rm dev cargo run -q --example gen_types

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::ExitCode;

mod ts;

fn run() -> Result<(), String> {
    let api = Path::new(env!("CARGO_MANIFEST_DIR")).join("web/src/api");
    let text = std::fs::read_to_string(api.join("openapi.json")).map_err(|e| format!("openapi.json: {e}"))?;
    let doc = serde_json::from_str(&text).map_err(|e| format!("openapi.json: {e}"))?;
    let types = ts::generate(&doc)?;
    std::fs::write(api.join("schema.d.ts"), types).map_err(|e| format!("schema.d.ts: {e}"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gen_types: {e}");
            ExitCode::FAILURE
        }
    }
}
