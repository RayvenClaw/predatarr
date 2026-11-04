//! The API reference for people (`GET /api/v1/reference`): the OpenAPI document as one HTML page,
//! built on the server from the document itself, so it can never describe something the API does not
//! do. No script and no dependency: the page is plain HTML with a small stylesheet from
//! `/api/v1/reference.css` (the content security policy allows no inline style).

use std::fmt::Write as _;

use serde_json::Value;

/// The stylesheet. Kept short: the browser's own defaults do the rest.
pub const CSS: &str = "\
body{font:16px/1.5 system-ui,sans-serif;max-width:60rem;margin:0 auto;padding:1rem;color:#1b1b1b;background:#fff}\
@media (prefers-color-scheme:dark){body{color:#e6e6e6;background:#161616}a{color:#8ab4f8}}\
code,pre{font-family:ui-monospace,monospace;font-size:.9em}\
h2{margin-top:2.5rem;border-bottom:1px solid #8886}\
section.op{margin:1.25rem 0;padding:.5rem 1rem;border:1px solid #8886;border-radius:.5rem}\
section.op h3{margin:.25rem 0}\
table{border-collapse:collapse;width:100%;margin:.5rem 0}\
th,td{text-align:left;vertical-align:top;padding:.2rem .5rem;border-bottom:1px solid #8884}\
.method{font-weight:700}.note{opacity:.75}\
";

/// HTML text: the five characters that matter. Everything from the document goes through it.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// An anchor id: schema and operation names are code identifiers, but stay safe regardless.
fn id(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') { c } else { '_' }).collect()
}

/// Paragraphs of a description, escaped. Markdown is not rendered: the text is plain enough to read.
fn paragraphs(text: &str) -> String {
    text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()).fold(String::new(), |mut out, p| {
        let _ = write!(out, "<p>{}</p>", esc(p));
        out
    })
}

/// A schema as a short type expression with links to named schemas.
fn type_of(schema: &Value) -> String {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        let name = r.rsplit('/').next().unwrap_or(r);
        return format!("<a href=\"#schema-{}\">{}</a>", id(name), esc(name));
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        if let Some(list) = schema.get(key).and_then(Value::as_array) {
            let sep = if key == "allOf" { " and " } else { " or " };
            return list.iter().map(type_of).collect::<Vec<_>>().join(sep);
        }
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array) {
        let shown: Vec<String> =
            options.iter().map(|o| format!("<code>{}</code>", esc(&o.to_string().replace('"', "")))).collect();
        return format!("one of {}", shown.join(", "));
    }
    let named = |t: &str| match t {
        "array" => format!("array of {}", schema.get("items").map_or_else(|| "anything".to_owned(), type_of)),
        "object" => "object".to_owned(),
        "string" => match schema.get("format").and_then(Value::as_str) {
            Some(f) => format!("string ({})", esc(f)),
            None => "string".to_owned(),
        },
        "integer" | "number" => match schema.get("format").and_then(Value::as_str) {
            Some(f) => format!("{t} ({})", esc(f)),
            None => t.to_owned(),
        },
        other => esc(other),
    };
    match schema.get("type") {
        Some(Value::String(t)) => named(t),
        Some(Value::Array(types)) => types.iter().filter_map(Value::as_str).map(named).collect::<Vec<_>>().join(" or "),
        _ => "anything".to_owned(),
    }
}

fn body_of(content: &Value) -> String {
    let Some(map) = content.as_object() else { return String::new() };
    map.iter().fold(String::new(), |mut out, (mime, v)| {
        let ty = v.get("schema").map_or_else(String::new, |s| format!(": {}", type_of(s)));
        let _ = write!(out, "<code>{}</code>{ty} ", esc(mime));
        out
    })
}

fn operation(out: &mut String, method: &str, path: &str, op: &Value) {
    let oid = op.get("operationId").and_then(Value::as_str).unwrap_or("");
    let public =
        op.get("security").and_then(Value::as_array).is_some_and(|s| s.iter().any(|r| r == &serde_json::json!({})));
    let _ = write!(
        out,
        "<section class=\"op\" id=\"op-{}\"><h3><span class=\"method\">{}</span> <code>{}</code></h3>",
        id(oid),
        esc(&method.to_ascii_uppercase()),
        esc(path)
    );
    let _ = write!(
        out,
        "<p class=\"note\">{}</p>",
        if public { "Public: no sign-in needed." } else { "Needs a session or an API key." }
    );
    if let Some(s) = op.get("summary").and_then(Value::as_str) {
        out.push_str(&paragraphs(s));
    }
    if let Some(d) = op.get("description").and_then(Value::as_str) {
        out.push_str(&paragraphs(d));
    }
    if let Some(params) = op.get("parameters").and_then(Value::as_array).filter(|p| !p.is_empty()) {
        out.push_str("<table><tr><th>Parameter</th><th>In</th><th>Type</th><th></th></tr>");
        for p in params {
            let required = p.get("required").and_then(Value::as_bool).unwrap_or(false);
            let _ = write!(
                out,
                "<tr><td><code>{}</code>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc(p.get("name").and_then(Value::as_str).unwrap_or("")),
                if required { " (required)" } else { "" },
                esc(p.get("in").and_then(Value::as_str).unwrap_or("")),
                p.get("schema").map_or_else(String::new, type_of),
                esc(p.get("description").and_then(Value::as_str).unwrap_or(""))
            );
        }
        out.push_str("</table>");
    }
    if let Some(body) = op.get("requestBody") {
        let _ = write!(out, "<p><strong>Body:</strong> {}</p>", body_of(body.get("content").unwrap_or(&Value::Null)));
    }
    if let Some(responses) = op.get("responses").and_then(Value::as_object) {
        out.push_str("<table><tr><th>Answer</th><th></th></tr>");
        for (code, r) in responses {
            let _ = write!(
                out,
                "<tr><td><code>{}</code></td><td>{} {}</td></tr>",
                esc(code),
                esc(r.get("description").and_then(Value::as_str).unwrap_or("")),
                body_of(r.get("content").unwrap_or(&Value::Null))
            );
        }
        out.push_str("</table>");
    }
    out.push_str("</section>");
}

/// The page for `doc`, an OpenAPI document.
pub fn render(doc: &Value) -> String {
    let title = doc.pointer("/info/title").and_then(Value::as_str).unwrap_or("predatarr");
    let mut out = String::with_capacity(512 * 1024);
    let _ = write!(
        out,
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{0} API reference</title><link rel=\"stylesheet\" href=\"reference.css\"></head><body>\
         <h1>{0} API reference</h1>",
        esc(title)
    );
    out.push_str(
        "<p>The HTTP API under <code>/api/v1</code> (below your base path, if you set one). Everything but the \
         routes marked public needs a session cookie or an API key sent as <code>X-Api-Key</code> (create one under \
         Settings, API access). Requests that change something send <code>Content-Type: application/json</code> \
         and, from a browser, a matching <code>Origin</code>. Errors are \
         <code>{\"error\":{\"code\":\"...\",\"message\":\"...\",\"request_id\":\"...\"}}</code>. Times are Unix seconds. \
         The same description as data: <a href=\"openapi.json\">openapi.json</a>. A read-only view for AI agents is \
         under <code>/api/v1/ai</code>.</p>",
    );

    // Operations by tag, in the document's order of paths.
    let mut by_tag: std::collections::BTreeMap<String, Vec<(String, String, &Value)>> =
        std::collections::BTreeMap::new();
    if let Some(paths) = doc.get("paths").and_then(Value::as_object) {
        for (path, item) in paths {
            let Some(item) = item.as_object() else { continue };
            for (method, op) in item {
                if !matches!(method.as_str(), "get" | "post" | "put" | "patch" | "delete" | "head" | "options") {
                    continue;
                }
                let tag = op.pointer("/tags/0").and_then(Value::as_str).unwrap_or("other").to_owned();
                by_tag.entry(tag).or_default().push((path.clone(), method.clone(), op));
            }
        }
    }
    out.push_str("<h2>Contents</h2><ul>");
    for (tag, ops) in &by_tag {
        let _ = write!(out, "<li><a href=\"#tag-{}\">{}</a> ({})</li>", id(tag), esc(tag), ops.len());
    }
    out.push_str("<li><a href=\"#schemas\">Schemas</a></li></ul>");
    for (tag, ops) in &by_tag {
        let _ = write!(out, "<h2 id=\"tag-{}\">{}</h2>", id(tag), esc(tag));
        for (path, method, op) in ops {
            operation(&mut out, method, path, op);
        }
    }

    out.push_str("<h2 id=\"schemas\">Schemas</h2>");
    if let Some(schemas) = doc.pointer("/components/schemas").and_then(Value::as_object) {
        for (name, s) in schemas {
            let _ = write!(out, "<section class=\"op\" id=\"schema-{}\"><h3>{}</h3>", id(name), esc(name));
            if let Some(d) = s.get("description").and_then(Value::as_str) {
                out.push_str(&paragraphs(d));
            }
            match s.get("properties").and_then(Value::as_object) {
                Some(props) => {
                    let required: Vec<&str> = s
                        .get("required")
                        .and_then(Value::as_array)
                        .map(|r| r.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    out.push_str("<table><tr><th>Field</th><th>Type</th><th></th></tr>");
                    for (field, p) in props {
                        let _ = write!(
                            out,
                            "<tr><td><code>{}</code>{}</td><td>{}</td><td>{}</td></tr>",
                            esc(field),
                            if required.contains(&field.as_str()) { " (required)" } else { "" },
                            type_of(p),
                            esc(p.get("description").and_then(Value::as_str).unwrap_or(""))
                        );
                    }
                    out.push_str("</table>");
                }
                None => {
                    let _ = write!(out, "<p>{}</p>", type_of(s));
                }
            }
            out.push_str("</section>");
        }
    }
    out.push_str("</body></html>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn everything_from_the_document_is_escaped() {
        let doc = json!({
            "info": { "title": "<script>alert(1)</script>" },
            "paths": { "/a/{id}<b>": { "get": {
                "operationId": "x\"y", "summary": "<img src=x onerror=alert(1)>",
                "parameters": [{ "name": "q\"><i>", "in": "query", "schema": { "type": "string" } }],
                "responses": { "200": { "description": "<u>ok</u>" } }
            } } },
            "components": { "schemas": { "Evil<>": { "description": "a & b", "properties": { "f\"": { "enum": ["<x>"] } } } } }
        });
        let html = render(&doc);
        for bad in ["<script>", "<img", "<i>", "<u>", "<b>", "<x>", "onerror=alert(1)>"] {
            assert!(!html.contains(bad), "{bad} was not escaped in: {html}");
        }
        assert!(html.contains("&lt;script&gt;") && html.contains("a &amp; b"));
        assert!(html.contains("id=\"op-x_y\""), "ids are made safe");
    }

    #[test]
    fn types_read_as_short_expressions() {
        assert_eq!(type_of(&json!({ "$ref": "#/components/schemas/Thing" })), "<a href=\"#schema-Thing\">Thing</a>");
        assert_eq!(type_of(&json!({ "type": ["string", "null"] })), "string or null");
        assert_eq!(
            type_of(&json!({ "type": "array", "items": { "type": "integer", "format": "int64" } })),
            "array of integer (int64)"
        );
        assert!(
            type_of(&json!({ "oneOf": [{ "type": "string" }, { "type": "boolean" }] })).contains("string or boolean")
        );
    }
}
