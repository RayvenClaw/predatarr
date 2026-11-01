//! web/src/api/schema.d.ts must be what the generator writes from web/src/api/openapi.json (SPEC §9.1).
//! Regenerate with:
//!   docker compose run --rm dev cargo run -q --example gen_types

use serde_json::{Value, json};

#[path = "../examples/gen_types/ts.rs"]
mod ts;

type Find = fn(&mut Value) -> &mut Value;
type Change = fn(&mut Value);

const STALE: &str = "web/src/api/schema.d.ts is stale; regenerate it: \
                     docker compose run --rm dev cargo run -q --example gen_types";

#[test]
fn committed_types_match_the_committed_document() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/web/src/api");
    let doc = std::fs::read_to_string(format!("{dir}/openapi.json")).expect("openapi.json is missing");
    let committed = std::fs::read_to_string(format!("{dir}/schema.d.ts")).expect("schema.d.ts is missing");
    let doc = serde_json::from_str(&doc).expect("openapi.json is not JSON");
    let fresh = ts::generate(&doc).expect("the generator refused the document");
    assert!(committed == fresh, "{STALE}");
}

/// The smallest document the generator accepts, with `schema` in every place a schema can sit.
fn document(schema: Value) -> Value {
    json!({
        "openapi": "3.1.0",
        "paths": {
            "/x": {
                "post": {
                    "operationId": "x",
                    "parameters": [{ "name": "q", "in": "query", "required": true, "schema": schema }],
                    "requestBody": { "content": { "application/json": { "schema": schema } } },
                    "responses": { "200": { "description": "", "content": { "application/json": { "schema": schema } } } },
                },
            },
        },
        "components": {
            "schemas": {
                "Named": {
                    "type": "object",
                    "properties": {
                        "property": schema,
                        "list": { "type": "array", "items": schema },
                        "map": { "type": "object", "additionalProperties": schema },
                        "union": { "oneOf": [{ "type": "null" }, schema] },
                        "both": { "allOf": [{ "$ref": "#/components/schemas/Named" }, schema] },
                    },
                },
            },
        },
    })
}

fn refused(doc: &Value) -> String {
    ts::generate(doc).expect_err("the generator took a document it must refuse")
}

#[test]
fn the_base_document_is_accepted() {
    let types = ts::generate(&document(json!({ "type": "string" }))).unwrap();
    assert!(types.contains("property?: string;"), "{types}");
}

/// A keyword the generator does not know could change the type, so it stops the run wherever it
/// sits, with the place and the keyword in the message.
#[test]
fn an_unknown_schema_keyword_fails_in_every_place() {
    for keyword in ["anyOf", "not", "const", "discriminator", "prefixItems", "nullable", "patternProperties", "x-new"] {
        let error = refused(&document(json!({ "type": "string", keyword: true })));
        assert!(error.contains(&format!("unsupported key `{keyword}`")), "{keyword}: {error}");
    }
    let places: [(&str, Find); 9] = [
        ("#/paths//x/post/parameters/query/q", |d| &mut d["paths"]["/x"]["post"]["parameters"][0]["schema"]),
        ("#/paths//x/post/requestBody/content/application/json", |d| {
            &mut d["paths"]["/x"]["post"]["requestBody"]["content"]["application/json"]["schema"]
        }),
        ("#/paths//x/post/responses/200/content/application/json", |d| {
            &mut d["paths"]["/x"]["post"]["responses"]["200"]["content"]["application/json"]["schema"]
        }),
        ("#/components/schemas/Named/property", |d| property(d, "property")),
        ("#/components/schemas/Named/list", |d| &mut property(d, "list")["items"]),
        ("#/components/schemas/Named/map", |d| &mut property(d, "map")["additionalProperties"]),
        ("#/components/schemas/Named/union/oneOf/1", |d| &mut property(d, "union")["oneOf"][1]),
        ("#/components/schemas/Named/both", |d| &mut property(d, "both")["allOf"][1]),
        ("#/components/schemas/Named", |d| &mut d["components"]["schemas"]["Named"]),
    ];
    for (place, find) in places {
        let mut doc = document(json!({ "type": "string" }));
        find(&mut doc)["x-new"] = json!(true);
        assert_eq!(refused(&doc), format!("{place}: unsupported key `x-new`"));
    }
}

fn property<'a>(doc: &'a mut Value, name: &str) -> &'a mut Value {
    &mut doc["components"]["schemas"]["Named"]["properties"][name]
}

#[test]
fn an_unknown_key_outside_a_schema_fails() {
    let string = json!({ "type": "string" });
    let changes: [(&str, Change); 7] = [
        ("#: unsupported key `webhooks`", |d| d["webhooks"] = json!({})),
        ("#/components: unsupported key `responses`", |d| d["components"]["responses"] = json!({})),
        ("#/paths//x: unsupported key `parameters`", |d| d["paths"]["/x"]["parameters"] = json!([])),
        ("#/paths//x/post: unsupported key `callbacks`", |d| d["paths"]["/x"]["post"]["callbacks"] = json!({})),
        ("#/paths//x/post: unsupported key `style`", |d| {
            d["paths"]["/x"]["post"]["parameters"][0]["style"] = json!("form")
        }),
        ("#/paths//x/post/responses/200: unsupported key `headers`", |d| {
            d["paths"]["/x"]["post"]["responses"]["200"]["headers"] = json!({})
        }),
        ("#/paths//x/post/requestBody/content/application/json: unsupported key `example`", |d| {
            d["paths"]["/x"]["post"]["requestBody"]["content"]["application/json"]["example"] = json!(1)
        }),
    ];
    for (expected, change) in changes {
        let mut doc = document(string.clone());
        change(&mut doc);
        assert_eq!(refused(&doc), expected);
    }
}

#[test]
fn a_schema_it_cannot_type_exactly_fails() {
    for (schema, expected) in [
        (json!({ "type": "file" }), "unsupported type `file`"),
        (json!({ "type": [] }), "empty type list"),
        (json!({ "type": 1 }), "expected a string"),
        (json!(true), "expected an object"),
        (json!({ "$ref": "#/components/schemas/Missing" }), "does not exist: `Missing`"),
        (json!({ "$ref": "other.json#/Named" }), "unsupported $ref"),
        (json!({ "type": "integer", "enum": [1, 2] }), "only string enums"),
        (json!({ "type": "object", "enum": ["a"] }), "only string enums"),
        (json!({ "type": "string", "enum": [] }), "empty enum"),
        (json!({ "oneOf": [] }), "empty oneOf"),
        (json!({ "allOf": [] }), "empty allOf"),
        (json!({ "type": "object", "oneOf": [{ "type": "string" }] }), "unsupported composition"),
        (json!({ "properties": {}, "allOf": [{ "type": "string" }] }), "unsupported composition"),
        (json!({ "type": "object", "required": ["a"] }), "`required` without `properties`"),
        (json!({ "type": "object", "properties": {}, "required": ["a"] }), "property `a` does not exist"),
    ] {
        let error = refused(&document(schema));
        assert!(error.contains(expected), "expected {expected:?}, got {error:?}");
    }
}

#[test]
fn a_repeated_operation_id_fails() {
    let mut doc = document(json!({ "type": "string" }));
    let post = doc["paths"]["/x"]["post"].clone();
    doc["paths"]["/y"] = json!({ "get": post });
    assert_eq!(refused(&doc), "#/paths//y/get: operationId `x` appears twice");
}

#[test]
fn a_document_of_another_kind_fails() {
    let mut old = document(json!({ "type": "string" }));
    old["openapi"] = json!("3.0.3");
    assert!(refused(&old).contains("unsupported version `3.0.3`"));
    assert_eq!(refused(&json!([])), "#: expected an object");
    assert_eq!(refused(&json!({})), "#: not an OpenAPI document");
}

/// Text from the document cannot end a comment or a string and turn into code.
#[test]
fn document_text_stays_inside_comments_and_strings() {
    let schema = json!({
        "type": "object",
        "properties": { "a\"; b: string; \"": { "type": "string", "description": "x */ export const y = 1; /* z" } },
    });
    let types = ts::generate(&document(schema)).unwrap();
    assert!(types.contains("/** @description x *\\/ export const y = 1; /* z */"), "{types}");
    assert!(types.contains("\"a\\\"; b: string; \\\"\"?: string;"), "{types}");
}
