//! TypeScript types from the OpenAPI document. They are erased at build, so nothing here reaches
//! the shipped code; the danger is a type that quietly says less than the document. So every key of
//! the document must be one this file knows, and anything else stops the run: a new keyword from a
//! utoipa update gets a decision, not a silent `unknown`.

use serde_json::{Map, Value};

const HEADER: &str = "/**
 * Generated from openapi.json by examples/gen_types (`cargo run --example gen_types`).
 * Do not make direct changes to the file.
 */

";

const METHODS: [&str; 8] = ["get", "put", "post", "delete", "options", "head", "patch", "trace"];
const PARAMETER_PLACES: [&str; 4] = ["query", "header", "path", "cookie"];

const ROOT_KEYS: &[&str] = &["openapi", "info", "paths", "components", "security", "tags", "servers"];
const COMPONENT_KEYS: &[&str] = &["schemas", "securitySchemes"];
const OPERATION_KEYS: &[&str] = &[
    "tags",
    "summary",
    "description",
    "operationId",
    "deprecated",
    "parameters",
    "requestBody",
    "responses",
    "security",
];
const PARAMETER_KEYS: &[&str] = &["name", "in", "description", "required", "schema"];
const REQUEST_BODY_KEYS: &[&str] = &["description", "required", "content"];
const RESPONSE_KEYS: &[&str] = &["description", "content"];
const MEDIA_TYPE_KEYS: &[&str] = &["schema"];
/// What a schema may say: its shape, its comment, and limits a TypeScript type cannot express.
const SCHEMA_KEYS: &[&str] = &[
    "$ref",
    "type",
    "enum",
    "oneOf",
    "allOf",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "title",
    "description",
    "format",
    "default",
    "deprecated",
    "minimum",
    "maximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "pattern",
    "propertyNames",
];

enum Ty {
    Keyword(&'static str),
    Text(String),
    Array(Box<Ty>),
    Union(Vec<Ty>),
    Intersection(Vec<Ty>),
    Object(Vec<Member>),
}

struct Member {
    comment: Option<String>,
    key: String,
    optional: bool,
    ty: Ty,
}

impl Member {
    fn new(key: &str, optional: bool, ty: Ty) -> Self {
        Self { comment: None, key: key.to_owned(), optional, ty }
    }

    fn comment(mut self, comment: Option<String>) -> Self {
        self.comment = comment;
        self
    }
}

/// Primitive keywords repeat at most once in a union (`integer | number` is one `number`).
fn dedupe(types: Vec<Ty>) -> Vec<Ty> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for ty in types {
        if let Ty::Keyword(word) = ty
            && word != "unknown"
        {
            if seen.contains(&word) {
                continue;
            }
            seen.push(word);
        }
        out.push(ty);
    }
    out
}

fn union(mut types: Vec<Ty>) -> Ty {
    if types.len() == 1 { types.remove(0) } else { Ty::Union(dedupe(types)) }
}

fn intersection(mut types: Vec<Ty>) -> Ty {
    if types.len() == 1 { types.remove(0) } else { Ty::Intersection(dedupe(types)) }
}

/// A string literal the way the TypeScript printer writes one: ASCII only.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{b}' => out.push_str("\\v"),
            '\u{c}' => out.push_str("\\f"),
            '\0' if chars.peek().is_some_and(char::is_ascii_digit) => out.push_str("\\x00"),
            '\0' => out.push_str("\\0"),
            ' '..='\u{7e}' | '\u{7f}' => out.push(c),
            _ => {
                let mut units = [0; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04X}"));
                }
            }
        }
    }
    out.push('"');
    out
}

fn property_key(key: &str) -> String {
    let number = key.parse::<f64>().is_ok_and(|n| n.is_finite() && n.to_string() == key);
    if number && !key.starts_with('-') {
        return key.to_owned();
    }
    let mut chars = key.chars();
    let start = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$');
    if start && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
        return key.to_owned();
    }
    quoted(key)
}

fn render(ty: &Ty, indent: usize, out: &mut String) {
    let grouped = |ty: &Ty, out: &mut String| {
        if matches!(ty, Ty::Union(_) | Ty::Intersection(_)) {
            out.push('(');
            render(ty, indent, out);
            out.push(')');
        } else {
            render(ty, indent, out);
        }
    };
    let joined = |types: &[Ty], separator: &str, out: &mut String| {
        for (i, ty) in types.iter().enumerate() {
            if i > 0 {
                out.push_str(separator);
            }
            grouped(ty, out);
        }
    };
    match ty {
        Ty::Keyword(word) => out.push_str(word),
        Ty::Text(text) => out.push_str(text),
        Ty::Array(item) => {
            grouped(item, out);
            out.push_str("[]");
        }
        Ty::Union(types) => joined(types, " | ", out),
        Ty::Intersection(types) => joined(types, " & ", out),
        Ty::Object(members) => {
            out.push_str("{\n");
            render_members(members, indent + 1, out);
            out.push_str(&"    ".repeat(indent));
            out.push('}');
        }
    }
}

fn render_members(members: &[Member], indent: usize, out: &mut String) {
    let pad = "    ".repeat(indent);
    for member in members {
        if let Some(comment) = &member.comment {
            for line in comment.lines() {
                out.push_str(&pad);
                out.push_str(line.trim_end());
                out.push('\n');
            }
        }
        out.push_str(&pad);
        out.push_str(&member.key);
        if member.optional {
            out.push('?');
        }
        out.push_str(": ");
        render(&member.ty, indent, out);
        out.push_str(";\n");
    }
}

fn check_keys(object: &Map<String, Value>, allowed: &[&str], path: &str) -> Result<(), String> {
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) => Err(format!("{path}: unsupported key `{key}`")),
        None => Ok(()),
    }
}

fn object<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>, String> {
    value.as_object().ok_or_else(|| format!("{path}: expected an object"))
}

fn array<'a>(value: &'a Value, path: &str) -> Result<&'a Vec<Value>, String> {
    value.as_array().ok_or_else(|| format!("{path}: expected an array"))
}

fn text<'a>(value: &'a Value, path: &str) -> Result<&'a str, String> {
    value.as_str().ok_or_else(|| format!("{path}: expected a string"))
}

fn flag(parent: &Map<String, Value>, key: &str, path: &str) -> Result<bool, String> {
    match parent.get(key) {
        None => Ok(false),
        Some(value) => value.as_bool().ok_or_else(|| format!("{path}: `{key}` is not a boolean")),
    }
}

/// A comment's text: a line break keeps writing under the tag.
fn comment_text(text: &str) -> String {
    text.trim().replace("\r\n", "\n").replace('\n', "\n *     ")
}

fn default_text(value: &Value, path: &str) -> Result<String, String> {
    Ok(match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => match number.as_f64() {
            Some(float) if !number.is_i64() && !number.is_u64() => float.to_string(),
            _ => number.to_string(),
        },
        other => serde_json::to_string_pretty(other).map_err(|e| format!("{path}: {e}"))?,
    })
}

/// The comment above a member, from the object it was made from.
fn jsdoc(object: &Map<String, Value>, path: &str) -> Result<Option<String>, String> {
    let mut lines = Vec::new();
    for key in ["title", "summary"] {
        if let Some(value) = object.get(key) {
            let value = text(value, path)?;
            if !value.is_empty() {
                lines.push(comment_text(value));
            }
        }
    }
    if let Some(format) = object.get("format") {
        lines.push(format!("Format: {}", text(format, path)?));
    }
    if flag(object, "deprecated", path)? {
        lines.push("@deprecated".to_owned());
    }
    if let Some(description) = object.get("description") {
        let description = text(description, path)?;
        if !description.is_empty() {
            lines.push(format!("@description {}", comment_text(description)));
        }
    }
    if let Some(default) = object.get("default") {
        lines.push(format!("@default {}", comment_text(&default_text(default, path)?)));
    }
    if object.contains_key("enum") {
        let kind = match object.get("type") {
            None => "unknown".to_owned(),
            Some(Value::Array(kinds)) => {
                let kinds: Result<Vec<_>, _> = kinds.iter().map(|kind| text(kind, path)).collect();
                kinds?.join("|")
            }
            Some(kind) => text(kind, path)?.to_owned(),
        };
        lines.push(format!("@enum {{{kind}}}"));
    }
    if lines.is_empty() {
        return Ok(None);
    }
    let body = if lines.len() == 1 && !lines[0].contains('\n') {
        format!("* {} ", lines[0])
    } else {
        format!("*\n * {}\n ", lines.join("\n * "))
    };
    Ok(Some(format!("/*{}*/", body.replace("*/", "*\\/"))))
}

struct Generator<'a> {
    schemas: &'a Map<String, Value>,
    operations: Vec<Member>,
}

impl Generator<'_> {
    fn reference(&self, reference: &Value, path: &str) -> Result<Ty, String> {
        let reference = text(reference, path)?;
        let name = reference
            .strip_prefix("#/components/schemas/")
            .ok_or_else(|| format!("{path}: unsupported $ref `{reference}`"))?;
        if !self.schemas.contains_key(name) {
            return Err(format!("{path}: $ref to a schema that does not exist: `{name}`"));
        }
        Ok(Ty::Text(format!("components[\"schemas\"][{}]", quoted(name))))
    }

    fn schema(&self, value: &Value, path: &str) -> Result<Ty, String> {
        let schema = object(value, path)?;
        check_keys(schema, SCHEMA_KEYS, path)?;
        if let Some(reference) = schema.get("$ref") {
            return self.reference(reference, path);
        }
        if let Some(values) = schema.get("enum") {
            return Self::enumeration(schema, values, path);
        }
        let shapes = ["type", "properties", "required", "additionalProperties", "items"];
        let (one_of, all_of) = (schema.contains_key("oneOf"), schema.contains_key("allOf"));
        if (one_of && all_of) || ((one_of || all_of) && shapes.iter().any(|key| schema.contains_key(*key))) {
            return Err(format!("{path}: unsupported composition next to other shape keys"));
        }
        if let Some(variants) = schema.get("oneOf") {
            let mut types = Vec::new();
            for (i, variant) in array(variants, path)?.iter().enumerate() {
                types.push(self.schema(variant, &format!("{path}/oneOf/{i}"))?);
            }
            return if types.is_empty() { Err(format!("{path}: empty oneOf")) } else { Ok(union(types)) };
        }
        if let Some(parts) = schema.get("allOf") {
            let mut types = Vec::new();
            for part in array(parts, path)? {
                types.push(self.schema(part, path)?);
            }
            return if types.is_empty() { Err(format!("{path}: empty allOf")) } else { Ok(intersection(types)) };
        }
        match schema.get("type") {
            Some(Value::Array(kinds)) if !kinds.is_empty() => {
                let mut types = Vec::new();
                for kind in kinds {
                    types.push(self.typed(schema, text(kind, path)?, path)?);
                }
                Ok(union(types))
            }
            Some(Value::Array(_)) => Err(format!("{path}: empty type list")),
            Some(kind) => self.typed(schema, text(kind, path)?, path),
            None => self.object_or(schema, Ty::Keyword("unknown"), path),
        }
    }

    fn enumeration(schema: &Map<String, Value>, values: &Value, path: &str) -> Result<Ty, String> {
        let nullable = match schema.get("type") {
            Some(Value::String(kind)) if kind == "string" => false,
            Some(Value::Array(kinds))
                if kinds.len() == 2 && kinds.contains(&"string".into()) && kinds.contains(&"null".into()) =>
            {
                true
            }
            _ => return Err(format!("{path}: only string enums are supported")),
        };
        let mut types = Vec::new();
        for value in array(values, path)? {
            types.push(match value {
                Value::String(_) => Ty::Text(value.to_string()),
                Value::Null => Ty::Keyword("null"),
                _ => return Err(format!("{path}: only string enums are supported")),
            });
        }
        if types.is_empty() {
            return Err(format!("{path}: empty enum"));
        }
        if nullable {
            types.push(Ty::Keyword("null"));
        }
        Ok(union(types))
    }

    fn typed(&self, schema: &Map<String, Value>, kind: &str, path: &str) -> Result<Ty, String> {
        Ok(match kind {
            "null" => Ty::Keyword("null"),
            "string" => Ty::Keyword("string"),
            "integer" | "number" => Ty::Keyword("number"),
            "boolean" => Ty::Keyword("boolean"),
            "array" => {
                let item = match schema.get("items") {
                    Some(items) => self.schema(items, path)?,
                    None => Ty::Keyword("unknown"),
                };
                Ty::Array(Box::new(item))
            }
            "object" => self.object_or(schema, Ty::Text("Record<string, never>".to_owned()), path)?,
            other => return Err(format!("{path}: unsupported type `{other}`")),
        })
    }

    /// An object's members and index signature, or `empty` if the schema names neither.
    fn object_or(&self, schema: &Map<String, Value>, empty: Ty, path: &str) -> Result<Ty, String> {
        let required: Vec<&str> = match schema.get("required") {
            Some(names) => array(names, path)?.iter().map(|name| text(name, path)).collect::<Result<_, _>>()?,
            None => Vec::new(),
        };
        let properties = match schema.get("properties") {
            Some(properties) => object(properties, path)?,
            None if required.is_empty() => &Map::new(),
            None => return Err(format!("{path}: `required` without `properties`")),
        };
        if let Some(name) = required.iter().find(|name| !properties.contains_key(**name)) {
            return Err(format!("{path}: required property `{name}` does not exist"));
        }
        // A default means the server always sends the field, so only answers may rely on it.
        let answer = !path.contains("parameters") && !path.contains("requestBody");
        let mut members = Vec::new();
        for (name, value) in properties {
            let here = format!("{path}/{name}");
            let property = object(value, &here)?;
            let always = required.contains(&name.as_str()) || (answer && property.contains_key("default"));
            let ty = self.schema(value, &here)?;
            members.push(Member::new(&property_key(name), !always, ty).comment(jsdoc(property, &here)?));
        }
        let index = match schema.get("additionalProperties") {
            None | Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) => Some(Ty::Keyword("unknown")),
            Some(value) if object(value, path)?.is_empty() => Some(Ty::Keyword("unknown")),
            Some(value) => Some(self.schema(value, path)?),
        };
        Ok(match (members.is_empty(), index) {
            (true, None) => empty,
            (false, None) => Ty::Object(members),
            (true, Some(index)) => Ty::Object(vec![Member::new("[key: string]", false, index)]),
            (false, Some(index)) => Ty::Intersection(vec![
                Ty::Object(members),
                Ty::Object(vec![Member::new("[key: string]", false, index)]),
            ]),
        })
    }

    fn parameters(&self, parameters: &[Value], path: &str) -> Result<Member, String> {
        let mut seen = Vec::new();
        let mut places = Vec::new();
        for parameter in parameters {
            let parameter = object(parameter, path)?;
            check_keys(parameter, PARAMETER_KEYS, path)?;
            let name = text(parameter.get("name").ok_or_else(|| format!("{path}: unnamed parameter"))?, path)?;
            let place = text(parameter.get("in").ok_or_else(|| format!("{path}: parameter without `in`"))?, path)?;
            if !PARAMETER_PLACES.contains(&place) {
                return Err(format!("{path}: parameter `{name}` in `{place}`"));
            }
            if seen.contains(&(place, name)) {
                return Err(format!("{path}: parameter `{name}` appears twice"));
            }
            seen.push((place, name));
        }
        for place in PARAMETER_PLACES {
            let mut members = Vec::new();
            for parameter in parameters.iter().filter_map(Value::as_object) {
                if parameter["in"] != place {
                    continue;
                }
                let name = text(&parameter["name"], path)?;
                let here = format!("{path}/parameters/{place}/{name}");
                let ty = match parameter.get("schema") {
                    Some(schema) => self.schema(schema, &here)?,
                    None => return Err(format!("{here}: parameter without a schema")),
                };
                let optional = place != "path" && !flag(parameter, "required", &here)?;
                members.push(Member::new(&property_key(name), optional, ty).comment(jsdoc(parameter, &here)?));
            }
            places.push(if members.is_empty() {
                Member::new(place, true, Ty::Keyword("never"))
            } else {
                let optional = members.iter().all(|member| member.optional);
                Member::new(place, optional, Ty::Object(members))
            });
        }
        Ok(Member::new("parameters", false, Ty::Object(places)))
    }

    fn content(&self, content: &Value, path: &str) -> Result<Vec<Member>, String> {
        let mut members = Vec::new();
        for (media, value) in object(content, path)? {
            let here = format!("{path}/content/{media}");
            let entry = object(value, &here)?;
            check_keys(entry, MEDIA_TYPE_KEYS, &here)?;
            let ty = match entry.get("schema") {
                Some(schema) => self.schema(schema, &here)?,
                None => Ty::Keyword("unknown"),
            };
            members.push(Member::new(&property_key(media), false, ty));
        }
        Ok(members)
    }

    fn request_body(&self, operation: &Map<String, Value>, path: &str) -> Result<Member, String> {
        let Some(body) = operation.get("requestBody") else {
            return Ok(Member::new("requestBody", true, Ty::Keyword("never")));
        };
        let here = format!("{path}/requestBody");
        let body = object(body, &here)?;
        check_keys(body, REQUEST_BODY_KEYS, &here)?;
        let content = body.get("content").ok_or_else(|| format!("{here}: no content"))?;
        let members = self.content(content, &here)?;
        if members.is_empty() {
            return Err(format!("{here}: empty content"));
        }
        let ty = Ty::Object(vec![Member::new("content", false, Ty::Object(members))]);
        Ok(Member::new("requestBody", !flag(body, "required", &here)?, ty).comment(jsdoc(body, &here)?))
    }

    fn responses(&self, operation: &Map<String, Value>, path: &str) -> Result<Member, String> {
        let responses = operation.get("responses").ok_or_else(|| format!("{path}: no responses"))?;
        let mut members = Vec::new();
        for (status, value) in object(responses, path)? {
            let here = format!("{path}/responses/{status}");
            let response = object(value, &here)?;
            check_keys(response, RESPONSE_KEYS, &here)?;
            let headers = Ty::Object(vec![Member::new("[name: string]", false, Ty::Keyword("unknown"))]);
            let content = match response.get("content") {
                Some(content) => self.content(content, &here)?,
                None => Vec::new(),
            };
            let content = if content.is_empty() {
                Member::new("content", true, Ty::Keyword("never"))
            } else {
                Member::new("content", false, Ty::Object(content))
            };
            let ty = Ty::Object(vec![Member::new("headers", false, headers), content]);
            members.push(Member::new(&property_key(status), false, ty).comment(jsdoc(response, &here)?));
        }
        if members.is_empty() {
            return Err(format!("{path}: no responses"));
        }
        Ok(Member::new("responses", false, Ty::Object(members)))
    }

    fn operation(&mut self, value: &Value, path: &str) -> Result<Member, String> {
        let operation = object(value, path)?;
        check_keys(operation, OPERATION_KEYS, path)?;
        let id = text(operation.get("operationId").ok_or_else(|| format!("{path}: no operationId"))?, path)?;
        let key = property_key(id);
        if self.operations.iter().any(|member| member.key == key) {
            return Err(format!("{path}: operationId `{id}` appears twice"));
        }
        let parameters = match operation.get("parameters") {
            Some(parameters) => array(parameters, path)?.as_slice(),
            None => &[],
        };
        let members = vec![
            self.parameters(parameters, path)?,
            self.request_body(operation, path)?,
            self.responses(operation, path)?,
        ];
        self.operations.push(Member::new(&key, false, Ty::Object(members)));
        Ok(Member::new("", false, Ty::Text(format!("operations[{}]", quoted(id)))))
    }

    fn path_item(&mut self, url: &str, value: &Value) -> Result<Member, String> {
        let path = format!("#/paths/{url}");
        let item = object(value, &path)?;
        check_keys(item, &METHODS, &path)?;
        let mut members = vec![self.parameters(&[], &path)?];
        for method in METHODS {
            members.push(match item.get(method) {
                Some(operation) => {
                    let here = format!("{path}/{method}");
                    let mut member = self.operation(operation, &here)?;
                    member.key = method.to_owned();
                    member.comment(jsdoc(object(operation, &here)?, &here)?)
                }
                None => Member::new(method, true, Ty::Keyword("never")),
            });
        }
        Ok(Member::new(&property_key(url), false, Ty::Object(members)))
    }
}

/// The whole `schema.d.ts` for an OpenAPI document, or what in the document stopped it.
pub fn generate(doc: &Value) -> Result<String, String> {
    let root = object(doc, "#")?;
    check_keys(root, ROOT_KEYS, "#")?;
    let version = text(root.get("openapi").ok_or("#: not an OpenAPI document")?, "#/openapi")?;
    if !version.starts_with("3.1.") {
        return Err(format!("#/openapi: unsupported version `{version}`"));
    }
    let components = object(root.get("components").ok_or("#: no components")?, "#/components")?;
    check_keys(components, COMPONENT_KEYS, "#/components")?;
    let schemas = object(components.get("schemas").ok_or("#/components: no schemas")?, "#/components/schemas")?;
    let mut generator = Generator { schemas, operations: Vec::new() };

    let mut paths = Vec::new();
    for (url, item) in object(root.get("paths").ok_or("#: no paths")?, "#/paths")? {
        paths.push(generator.path_item(url, item)?);
    }
    if paths.is_empty() {
        return Err("#/paths: empty".to_owned());
    }
    let mut named = Vec::new();
    for (name, value) in schemas {
        let path = format!("#/components/schemas/{name}");
        let ty = generator.schema(value, &path)?;
        named.push(Member::new(&property_key(name), false, ty).comment(jsdoc(object(value, &path)?, &path)?));
    }
    let mut components = vec![Member::new("schemas", false, Ty::Object(named))];
    for empty in ["responses", "parameters", "requestBodies", "headers", "pathItems"] {
        components.push(Member::new(empty, false, Ty::Keyword("never")));
    }

    let mut out = String::from(HEADER);
    let mut interface = |name: &str, members: &[Member], after: &str| {
        out.push_str(&format!("export interface {name} {{\n"));
        render_members(members, 1, &mut out);
        out.push_str("}\n");
        out.push_str(after);
    };
    interface("paths", &paths, "export type webhooks = Record<string, never>;\n");
    interface("components", &components, "export type $defs = Record<string, never>;\n");
    interface("operations", &generator.operations, "");
    Ok(out)
}
