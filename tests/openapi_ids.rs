//! utoipa derives `operationId` from the handler's function name, so two
//! modules with a `status` handler collide silently; the type generator then
//! refuses the document. Fail here, in the Rust gate, instead.

use std::collections::HashMap;

#[test]
fn operation_ids_are_unique() {
    let doc = serde_json::to_value(predatarr::http::openapi()).unwrap();
    let mut seen: HashMap<String, String> = HashMap::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let id = op["operationId"].as_str().expect("every operation has an id").to_owned();
            let at = format!("{method} {path}");
            if let Some(first) = seen.insert(id.clone(), at.clone()) {
                panic!("operationId `{id}` is used by both {first} and {at}");
            }
        }
    }
}
