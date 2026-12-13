//! Deterministic, data-only API inventory. This module never owns transport.
use super::{route, validate_definition};
use crate::telemetry::definition::parse_document_with_limit;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};

const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;
const METHODS: &[&str] = &[
    "get", "head", "post", "put", "patch", "delete", "options", "trace",
];

pub fn import_documents(documents: &[Value]) -> Result<Value, String> {
    if documents.is_empty() || documents.len() > 16 {
        return Err("Supply 1–16 structured documents; coverage is incomplete".into());
    }
    let total = documents
        .iter()
        .filter_map(|d| d["text"].as_str())
        .try_fold(0usize, |n, s| n.checked_add(s.len()))
        .ok_or("Source limit exceeded; coverage is incomplete")?;
    if total > MAX_TOTAL_BYTES {
        return Err("Combined sources exceed 8 MiB; coverage is incomplete".into());
    }
    let started = Instant::now();
    let mut result: Option<Value> = None;
    let mut failures = Vec::new();
    let mut sources = Vec::new();
    for (index, document) in documents.iter().enumerate() {
        let source = document["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Source {}", index + 1));
        sources.push(source.clone());
        let imported = if started.elapsed() > Duration::from_secs(5) {
            Err("Import time limit reached; coverage is incomplete".into())
        } else if document.get("url").is_some() {
            Err("URL fetching is not supported in this slice; coverage is incomplete".into())
        } else if let Some(text) = document["text"].as_str() {
            import(text, &source)
        } else {
            Err("Missing structured document text; coverage is incomplete".into())
        };
        match imported {
            Ok(mut imported) => {
                if let Some(result) = &mut result {
                    result["operations"]
                        .as_array_mut()
                        .unwrap()
                        .append(imported["operations"].as_array_mut().unwrap());
                    result["warnings"]
                        .as_array_mut()
                        .unwrap()
                        .append(imported["warnings"].as_array_mut().unwrap());
                    result["definition_versions"]
                        .as_array_mut()
                        .unwrap()
                        .append(imported["definition_versions"].as_array_mut().unwrap());
                    if imported["coverage"]["complete"] != true {
                        result["coverage"]["complete"] = json!(false);
                    }
                    if imported["auth"]["type"] == "basic" {
                        result["auth"]["type"] = json!("basic");
                    }
                } else {
                    result = Some(imported);
                }
            }
            Err(error) => failures.push(format!("{source}: {error}")),
        }
    }
    let mut result = result.ok_or_else(|| failures.join("; "))?;
    result["sources"] = json!(sources);
    result["coverage"]["source_count"] = json!(documents.len());
    if !failures.is_empty() {
        result["coverage"]["complete"] = json!(false);
    }
    result["warnings"]
        .as_array_mut()
        .unwrap()
        .extend(failures.into_iter().map(Value::String));
    reconcile(&mut result)?;
    finish(&mut result)?;
    validate_definition(&result)?;
    Ok(result)
}

fn same_contract(left: &Value, right: &Value) -> bool {
    [
        "method",
        "path",
        "operation_kind",
        "documented_contract",
        "effective_servers",
        "effective_security",
        "security_schemes",
        "parameters",
        "request_body",
        "media_types",
    ]
    .iter()
    .all(|key| left[*key] == right[*key])
}

fn reconcile(definition: &mut Value) -> Result<(), String> {
    let started = Instant::now();
    let mut operations: Vec<Value> = Vec::new();
    let mut warnings = Vec::new();
    // ponytail: bounded inventories use a linear reconciliation scan; index if larger catalogs are admitted.
    for mut candidate in definition["operations"].as_array_mut().unwrap().drain(..) {
        if started.elapsed() > Duration::from_secs(3) {
            return Err("Reconciliation time limit reached; coverage is incomplete; no truncated catalog was returned".into());
        }
        candidate
            .as_object_mut()
            .unwrap()
            .remove("unsupported_reason");
        if let Some(existing) = operations
            .iter_mut()
            .find(|op| same_contract(op, &candidate))
        {
            warnings.push(json!(format!(
                "Duplicate documented operation {} {}; source evidence reconciled",
                candidate["method"], candidate["path"]
            )));
            existing["source_evidence"]
                .as_array_mut()
                .unwrap()
                .append(candidate["source_evidence"].as_array_mut().unwrap());
        } else {
            operations.push(candidate);
        }
    }
    let mut counts = HashMap::<String, usize>::new();
    for op in &operations {
        if let Some(id) = op["documented_id"].as_str().filter(|id| !id.is_empty()) {
            *counts.entry(id.to_owned()).or_default() += 1;
        }
    }
    let mut ids = HashSet::new();
    for op in &mut operations {
        let original = op["documented_id"].as_str().unwrap_or("").to_owned();
        let duplicate = counts.get(&original).is_some_and(|count| *count > 1);
        let mut id = if !original.is_empty() && original.len() <= 160 && !duplicate {
            original.clone()
        } else {
            let hash = digest(
                format!(
                    "{}:{}:{}:{}",
                    op["method"], op["path"], op["effective_servers"], op["operation_kind"]
                )
                .as_bytes(),
            );
            format!("operation-{}", &hash[..24])
        };
        while !ids.insert(id.clone()) {
            id.push('_');
        }
        op["id"] = json!(id);
        if duplicate || original.len() > 160 {
            let warning = format!("Duplicate or invalid documented operationId {original}; stable unique inventory identifiers assigned");
            let diagnostics = op["diagnostics"].as_array_mut().unwrap();
            if !diagnostics.contains(&json!(warning)) {
                diagnostics.push(json!(warning));
            }
            warnings.push(json!(warning));
        }
    }
    definition["operations"] = json!(operations);
    definition["coverage"]["known_operations"] = json!(operations.len());
    definition["warnings"]
        .as_array_mut()
        .unwrap()
        .extend(warnings);
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn escape(text: &str) -> String {
    text.replace('~', "~0").replace('/', "~1")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpecObject {
    PathItem,
    Operation,
    Schema,
    Parameter,
    RequestBody,
    Response,
    Media,
    Header,
    Link,
    Example,
    Callback,
    SecurityScheme,
    Encoding,
}

#[derive(Clone, Copy)]
enum Position {
    Object(SpecObject),
    Map(SpecObject),
    Array(SpecObject),
    Literal,
}

/// Object member names are grammar only in spec objects, never in user-data maps.
fn child_position(object: SpecObject, key: &str) -> Position {
    use Position::{Array, Literal, Map, Object};
    use SpecObject::*;
    if key.starts_with("x-") {
        return Literal;
    }
    match (object, key) {
        (PathItem, method) if METHODS.contains(&method) => Object(Operation),
        (PathItem | Operation, "parameters") => Array(Parameter),
        (Operation, "requestBody") => Object(RequestBody),
        (Operation, "responses") => Map(Response),
        (Operation, "callbacks") => Map(Callback),
        (Callback, _) => Object(PathItem),
        (Parameter | Header | Response | Media, "schema") => Object(Schema),
        (Parameter | Header | RequestBody | Response, "content") => Map(Media),
        (Parameter | Header | Media, "examples") => Map(Example),
        (Response | Encoding, "headers") => Map(Header),
        (Response, "links") => Map(Link),
        (Media, "encoding") => Map(Encoding),
        (
            Schema,
            "properties" | "patternProperties" | "$defs" | "definitions" | "dependentSchemas",
        ) => Map(Schema),
        (Schema, "allOf" | "anyOf" | "oneOf" | "prefixItems") => Array(Schema),
        (Schema | Parameter | Header, "items") => Object(Schema),
        (
            Schema,
            "not"
            | "contains"
            | "additionalProperties"
            | "additionalItems"
            | "unevaluatedProperties"
            | "unevaluatedItems"
            | "propertyNames"
            | "if"
            | "then"
            | "else"
            | "contentSchema",
        ) => Object(Schema),
        // Examples/defaults/enums/consts/values, extensions and unknown fields are data.
        _ => Literal,
    }
}

fn contract_has_reference(value: &Value, position: Position) -> bool {
    match position {
        Position::Literal => false,
        Position::Map(kind) => value.as_object().is_some_and(|map| {
            map.values()
                .any(|v| contract_has_reference(v, Position::Object(kind)))
        }),
        Position::Array(kind) => value.as_array().is_some_and(|items| {
            items
                .iter()
                .any(|v| contract_has_reference(v, Position::Object(kind)))
        }),
        Position::Object(kind) => value.as_object().is_some_and(|map| {
            map.contains_key("$ref")
                || map
                    .iter()
                    .any(|(key, child)| contract_has_reference(child, child_position(kind, key)))
        }),
    }
}

pub(super) fn has_operation_reference(value: &Value) -> bool {
    contract_has_reference(value, Position::Object(SpecObject::Operation))
}
pub(super) fn has_body_reference(value: &Value) -> bool {
    contract_has_reference(value, Position::Object(SpecObject::RequestBody))
}

struct Resolver<'a> {
    document: &'a Value,
    started: Instant,
    nodes: usize,
    bytes: usize,
    pointers: Vec<String>,
    diagnostics: Vec<String>,
}
impl Resolver<'_> {
    fn resolve(
        &mut self,
        value: &Value,
        stack: &mut Vec<String>,
        depth: usize,
        position: Position,
    ) -> Value {
        self.nodes += 1;
        if let Some(text) = value.as_str() {
            self.bytes = self.bytes.saturating_add(text.len());
        }
        if depth > 32
            || self.nodes > 100_000
            || self.bytes > MAX_TOTAL_BYTES
            || self.started.elapsed() > Duration::from_secs(3)
        {
            if !self.diagnostics.iter().any(|d| d.contains("limit")) {
                self.diagnostics.push("Reference expansion depth/node/byte/time limit reached; coverage is incomplete".into());
            }
            return json!({"$ref":"unresolved:limit"});
        }
        match value {
            Value::Array(values) => Value::Array(
                values
                    .iter()
                    .map(|v| {
                        self.resolve(
                            v,
                            stack,
                            depth + 1,
                            match position {
                                Position::Array(kind) => Position::Object(kind),
                                _ => Position::Literal,
                            },
                        )
                    })
                    .collect(),
            ),
            Value::Object(map) => {
                let mut result = serde_json::Map::new();
                let spec_object = if let Position::Object(kind) = position {
                    Some(kind)
                } else {
                    None
                };
                if let Some(reference) = map.get("$ref").filter(|_| spec_object.is_some()) {
                    let target = reference.as_str().and_then(|reference| {
                        if matches!(spec_object, Some(SpecObject::Operation | SpecObject::Media | SpecObject::Encoding)) {
                            self.diagnostics.push("Unsupported reference position; coverage is incomplete".into()); return None;
                        }
                        let Some(pointer) = reference.strip_prefix('#').filter(|p| p.is_empty() || p.starts_with('/')) else {
                            self.diagnostics.push(format!("Unsupported external reference {reference}; no fetch was made; coverage is incomplete")); return None;
                        };
                        if stack.iter().any(|p| p == pointer) {
                            self.diagnostics.push(format!("Cyclic reference {reference}; coverage is incomplete")); return None;
                        }
                        let Some(target) = self.document.pointer(pointer) else {
                            self.diagnostics.push(format!("Unresolved reference {reference}; coverage is incomplete")); return None;
                        };
                        let boolean_schema = spec_object == Some(SpecObject::Schema) && target.is_boolean()
                            && self.document["openapi"].as_str().is_some_and(|version| version.starts_with("3.1.") || version.starts_with("3.2."));
                        if !target.is_object() && !boolean_schema {
                            self.diagnostics.push(format!("Invalid reference target {reference}: expected an object (boolean schemas require an OpenAPI 3.1+ schema position); coverage is incomplete"));
                            return None;
                        }
                        if !self.pointers.iter().any(|p| p == pointer) { self.pointers.push(pointer.to_owned()); }
                        stack.push(pointer.to_owned());
                        let resolved = self.resolve(target, stack, depth + 1, position);
                        stack.pop();
                        Some(resolved)
                    });
                    if let Some(Value::Bool(boolean)) = target {
                        if map.len() == 1 {
                            return Value::Bool(boolean);
                        }
                        self.diagnostics.push("Unsupported boolean schema reference with sibling constraints; coverage is incomplete".into());
                        result.insert("$ref".into(), reference.clone());
                    } else if let Some(Value::Object(target)) = target {
                        result = target;
                    } else {
                        result.insert("$ref".into(), reference.clone());
                        if !reference.is_string() {
                            self.diagnostics
                                .push("Invalid reference; coverage is incomplete".into());
                        }
                    }
                }
                for (key, child) in map
                    .iter()
                    .filter(|(key, _)| key.as_str() != "$ref" || spec_object.is_none())
                {
                    self.bytes = self.bytes.saturating_add(key.len());
                    let child_position = match position {
                        Position::Object(kind) => child_position(kind, key),
                        Position::Map(kind) => Position::Object(kind),
                        _ => Position::Literal,
                    };
                    let resolved = self.resolve(child, stack, depth + 1, child_position);
                    if result.get(key).is_some_and(|target| target != &resolved) {
                        self.diagnostics.push(format!(
                            "Conflicting reference sibling {key}; coverage is incomplete"
                        ));
                    }
                    result.insert(key.clone(), resolved);
                }
                Value::Object(result)
            }
            _ => value.clone(),
        }
    }
}

fn swagger_servers(document: &Value, operation: &Value) -> Value {
    json!(operation.get("schemes").unwrap_or(&document["schemes"]).as_array().map(|schemes| schemes.iter().filter_map(|scheme| {
        Some(json!({"url":format!("{}://{}{}", scheme.as_str()?, document["host"].as_str()?, document["basePath"].as_str().unwrap_or(""))}))
    }).collect::<Vec<_>>()).unwrap_or_default())
}

fn parameters(item: &Value, operation: &Value, diagnostics: &mut Vec<String>) -> Value {
    let mut parameters: Vec<Value> = Vec::new();
    for level in [item.get("parameters"), operation.get("parameters")]
        .into_iter()
        .flatten()
    {
        let Some(values) = level.as_array() else {
            diagnostics.push("Invalid parameters declaration".into());
            return level.clone();
        };
        let mut seen = HashSet::new();
        for parameter in values {
            let key = (parameter["in"].as_str(), parameter["name"].as_str());
            if key.0.is_none() || key.1.is_none() || !seen.insert(key) {
                diagnostics.push("Invalid or duplicate parameter declaration".into());
            }
            if let Some(existing) = parameters
                .iter_mut()
                .find(|p| p["in"] == parameter["in"] && p["name"] == parameter["name"])
            {
                *existing = parameter.clone();
            } else {
                parameters.push(parameter.clone());
            }
        }
    }
    json!(parameters)
}

pub fn import(text: &str, source: &str) -> Result<Value, String> {
    let started = Instant::now();
    let document: Value = parse_document_with_limit(text, MAX_SOURCE_BYTES)
        .map_err(|error| format!("{}: {}; coverage is incomplete", source, error.message))?;
    let swagger = document["swagger"] == "2.0";
    if !swagger
        && !document["openapi"]
            .as_str()
            .is_some_and(|s| s.starts_with("3."))
    {
        return Err("Expected OpenAPI 3 or Swagger 2 JSON/YAML; coverage is incomplete".into());
    }
    let servers = if swagger {
        swagger_servers(&document, &Value::Null)
    } else {
        document["servers"]
            .as_array()
            .cloned()
            .map(Value::Array)
            .unwrap_or_else(|| json!([]))
    };
    let hash = digest(text.as_bytes());
    let version = document["info"]["version"].clone();
    let mut resolver = Resolver {
        document: &document,
        started,
        nodes: 0,
        bytes: 0,
        pointers: vec![],
        diagnostics: vec![],
    };
    let schemes = if swagger {
        &document["securityDefinitions"]
    } else {
        &document["components"]["securitySchemes"]
    };
    let security_schemes = resolver.resolve(
        schemes,
        &mut vec![],
        0,
        Position::Map(SpecObject::SecurityScheme),
    );
    let root_diagnostics = std::mem::take(&mut resolver.diagnostics);
    let mut warnings = root_diagnostics.clone();
    let mut complete = warnings.is_empty();
    let mut operations = Vec::new();
    let mut output_bytes = 0;
    let mut items = VecDeque::new();
    for section in ["paths", "webhooks"] {
        if let Some(paths) = document[section].as_object() {
            for (path, item) in paths {
                if path.starts_with("x-") {
                    continue;
                }
                items.push_back((
                    path.clone(),
                    item.clone(),
                    format!("/{section}/{}", escape(path)),
                    section == "webhooks",
                ));
            }
        } else if section == "paths" && document["webhooks"].as_object().is_none() {
            return Err(
                "Specification needs a paths or webhooks object; coverage is incomplete".into(),
            );
        } else if !document[section].is_null() {
            complete = false;
            warnings.push(format!("Invalid {section} object; coverage is incomplete"));
        }
    }
    while let Some((path, original_item, pointer, inbound)) = items.pop_front() {
        resolver.pointers.clear();
        resolver.diagnostics.clear();
        let item = resolver.resolve(
            &original_item,
            &mut vec![],
            0,
            Position::Object(SpecObject::PathItem),
        );
        if !item.is_object() {
            resolver
                .diagnostics
                .push("Invalid path item; coverage is incomplete".into());
        }
        let pointers = resolver.pointers.clone();
        let item_diagnostics = resolver.diagnostics.clone();
        if !item_diagnostics.is_empty() {
            complete = false;
            warnings.extend(
                item_diagnostics
                    .iter()
                    .map(|d| format!("{source} {pointer}: {d}")),
            );
        }
        for method in METHODS {
            let Some(op) = item.get(*method) else {
                continue;
            };
            if let Some(callbacks) = op["callbacks"].as_object() {
                for (name, callback) in callbacks {
                    if let Some(paths) = callback.as_object() {
                        for (path, callback_item) in paths {
                            if path.starts_with("x-") || path == "$ref" {
                                continue;
                            }
                            items.push_back((
                                path.clone(),
                                callback_item.clone(),
                                format!(
                                    "{pointer}/{method}/callbacks/{}/{}",
                                    escape(name),
                                    escape(path)
                                ),
                                true,
                            ));
                        }
                    }
                }
            }
            let mut diagnostics = root_diagnostics.clone();
            diagnostics.extend(item_diagnostics.clone());
            if !op.is_object() {
                diagnostics.push("Invalid operation object".into());
                complete = false;
            }
            let id = op["operationId"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{method}_{path}"));
            let effective_servers = if swagger {
                swagger_servers(&document, op)
            } else {
                op.get("servers")
                    .or_else(|| item.get("servers"))
                    .cloned()
                    .unwrap_or_else(|| servers.clone())
            };
            let effective_security = op
                .get("security")
                .or_else(|| document.get("security"))
                .cloned()
                .unwrap_or_else(|| json!([]));
            let parameters = parameters(&item, op, &mut diagnostics);
            let request_body = op.get("requestBody").cloned().unwrap_or(Value::Null);
            let request_media = if swagger {
                op.get("consumes")
                    .unwrap_or(&document["consumes"])
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            } else {
                request_body["content"]
                    .as_object()
                    .map(|m| m.keys().map(|s| json!(s)).collect())
                    .unwrap_or_default()
            };
            let mut response_media = if swagger {
                op.get("produces")
                    .unwrap_or(&document["produces"])
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            if !swagger {
                if let Some(responses) = op["responses"].as_object() {
                    for response in responses.values() {
                        if let Some(content) = response["content"].as_object() {
                            response_media.extend(content.keys().map(|key| json!(key)));
                        }
                    }
                }
            }
            response_media.sort_by_key(Value::to_string);
            response_media.dedup();
            let mut evidence = vec![
                json!({"source":source,"pointer":format!("{pointer}/{method}"),"hash":hash,"version":version}),
            ];
            evidence.extend(pointers.iter().map(
                |pointer| json!({"source":source,"pointer":pointer,"hash":hash,"version":version}),
            ));
            let entry = json!({"id":id,"documented_id":op["operationId"],"method":method.to_ascii_uppercase(),"path":path,
                "summary":op["summary"].as_str().unwrap_or(""),"read_only":false,
                "parameters":parameters,"request_body":request_body,"effective_servers":effective_servers,
                "effective_security":effective_security,"security_schemes":security_schemes,
                "media_types":{"request":request_media,"response":response_media},
                "operation_kind":if inbound { "inbound" } else { "outbound" },
                "definition_version":version,"documented_contract":op,"diagnostics":diagnostics,"source_evidence":evidence});
            output_bytes += serde_json::to_vec(&entry)
                .map_err(|_| "Invalid operation data")?
                .len();
            if output_bytes > MAX_SOURCE_BYTES || started.elapsed() > Duration::from_secs(5) {
                return Err("Expanded definition byte/time limit reached; coverage is incomplete; no truncated catalog was returned".into());
            }
            operations.push(entry);
        }
    }
    let basic = operations
        .iter()
        .any(|op| basic_security(&op["effective_security"], &op["security_schemes"]));
    let mut definition = json!({"name":document["info"]["title"].as_str().filter(|s| !s.trim().is_empty() && s.len() <= 120).unwrap_or("Imported API"),
        "description":document["info"]["description"].as_str().unwrap_or(""),
        "instructions":"Use the structured catalog. Run explicitly reviewed reads; propose other supported operations for exact native user approval. Never retry an uncertain change without a new user request.",
        "servers":servers.as_array().unwrap().iter().filter_map(|s| s["url"].as_str()).collect::<Vec<_>>(),"auth":{"type":if basic { "basic" } else { "unsupported" }},
        "fields":[],"operations":operations,"test_operation":null,"sources":[source],"warnings":warnings,
        "definition_versions":[{"source":source,"version":version,"spec_version":document.get("openapi").unwrap_or(&document["swagger"])}],
        "coverage":{"complete":complete,"source_count":1,"known_operations":operations.len(),"unsupported_operations":0}});
    reconcile(&mut definition)?;
    finish(&mut definition)?;
    validate_definition(&definition)?;
    Ok(definition)
}

pub(super) fn basic_security(security: &Value, schemes: &Value) -> bool {
    security
        .as_array()
        .filter(|a| a.len() == 1)
        .and_then(|a| a[0].as_object())
        .filter(|o| o.len() == 1)
        .and_then(|o| o.iter().next())
        .is_some_and(|(name, scopes)| {
            scopes.as_array().is_some_and(|s| s.is_empty())
                && ((schemes[name]["type"] == "http"
                    && schemes[name]["scheme"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("basic")))
                    || schemes[name]["type"] == "basic")
        })
}

fn finish(definition: &mut Value) -> Result<(), String> {
    let started = Instant::now();
    let mut unsupported = 0;
    let mut test = Value::Null;
    for index in 0..definition["operations"].as_array().map_or(0, Vec::len) {
        if started.elapsed() > Duration::from_secs(3) {
            return Err("Contract validation time limit reached; coverage is incomplete; no truncated catalog was returned".into());
        }
        let id = definition["operations"][index]["id"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        if let Err(reason) = route(definition, &id) {
            definition["operations"][index]["unsupported_reason"] = json!(reason);
            unsupported += 1;
        } else if test.is_null()
            && definition["operations"][index]["method"] == "GET"
            && definition["operations"][index]["request_body"].is_null()
        {
            test = json!(id);
        }
    }
    definition["coverage"]["unsupported_operations"] = json!(unsupported);
    definition["test_operation"] = test;
    Ok(())
}
