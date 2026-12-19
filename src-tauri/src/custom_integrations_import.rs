//! Deterministic, data-only API inventory. This module never owns transport.
use super::{route, validate_definition, MAX_DEFINITION_BYTES};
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

fn reference_id(row: &Value) -> Result<String, String> {
    let mut canonical = row.clone();
    canonical.sort_all_objects();
    Ok(digest(
        &serde_json::to_vec(&canonical).map_err(|_| "Invalid reference evidence")?,
    ))
}
fn hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
fn validate_reference_registry(definition: &Value) -> Result<(), String> {
    let Some(registry) = definition.get("reference_evidence") else {
        return Ok(());
    };
    let registry = registry
        .as_object()
        .ok_or("Reference evidence registry must be an object")?;
    for (id, row) in registry {
        if !hex_digest(id)
            || !row.is_object()
            || row["source_role"] != "reference"
            || row["source"].as_str().is_none_or(str::is_empty)
            || !row["pointer"].is_string()
            || row.get("version").is_none()
            || row["hash"].as_str().is_none_or(|hash| !hex_digest(hash))
            || reference_id(row)? != *id
        {
            return Err("Invalid or tampered reference evidence registry entry".into());
        }
    }
    Ok(())
}
/// Indexed provenance never changes native primary ownership or executable contracts.
pub(super) fn validate_reference_evidence(definition: &Value) -> Result<(), String> {
    validate_reference_registry(definition)?;
    for operation in definition["operations"].as_array().into_iter().flatten() {
        for row in operation["source_evidence"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(id) = row.get("reference_id") {
                let id = id
                    .as_str()
                    .ok_or("Invalid indexed reference evidence identity")?;
                if row.as_object().is_none_or(|object| object.len() != 2)
                    || row["source_role"] != "reference"
                    || !hex_digest(id)
                    || definition["reference_evidence"].get(id).is_none()
                {
                    return Err("Dangling or malformed indexed reference evidence".into());
                }
            }
        }
    }
    Ok(())
}
pub(super) fn merge_reference_evidence(target: &mut Value, source: &Value) -> Result<(), String> {
    validate_reference_evidence(source)?;
    let Some(incoming) = source.get("reference_evidence").and_then(Value::as_object) else {
        return Ok(());
    };
    if target.get("reference_evidence").is_none() {
        target["reference_evidence"] = json!({});
    }
    let registry = target["reference_evidence"]
        .as_object_mut()
        .ok_or("Invalid reference evidence registry")?;
    for (id, row) in incoming {
        if registry.get(id).is_some_and(|previous| previous != row) {
            return Err("Conflicting reference evidence identity".into());
        }
        registry.insert(id.clone(), row.clone());
    }
    Ok(())
}
fn intern_operation_evidence(
    operation: &mut Value,
    registry: &mut serde_json::Map<String, Value>,
) -> Result<(), String> {
    for row in operation["source_evidence"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if row["source_role"] == "reference" && row.get("reference_id").is_none() {
            let id = reference_id(row)?;
            if registry.get(&id).is_some_and(|previous| previous != &*row) {
                return Err("Conflicting reference evidence identity".into());
            }
            registry.insert(id.clone(), row.clone());
            *row = json!({"reference_id":id,"source_role":"reference"});
        }
    }
    Ok(())
}
/// Preserve legacy inline wire shape unless redundant provenance exceeds admission.
pub(super) fn compact_reference_evidence_if_needed(definition: &mut Value) -> Result<(), String> {
    validate_reference_evidence(definition)?;
    if serde_json::to_vec(definition)
        .map_err(|_| "Invalid definition")?
        .len()
        <= MAX_SOURCE_BYTES
    {
        return Ok(());
    }
    let mut registry = definition
        .get("reference_evidence")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for operation in definition["operations"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        intern_operation_evidence(operation, &mut registry)?;
    }
    if !registry.is_empty() {
        definition["reference_evidence"] = Value::Object(registry);
    }
    validate_reference_evidence(definition)
}

pub fn import_documents(documents: &[Value]) -> Result<Value, String> {
    if documents.is_empty() || documents.len() > 16 {
        return Err("Supply 1–16 structured documents; coverage is incomplete".into());
    }
    let total = documents
        .iter()
        .chain(
            documents
                .iter()
                .flat_map(|d| d["reference_documents"].as_array().into_iter().flatten()),
        )
        .filter_map(|d| d["text"].as_str())
        .try_fold(0usize, |n, s| n.checked_add(s.len()))
        .ok_or("Source limit exceeded; coverage is incomplete")?;
    if total > MAX_TOTAL_BYTES {
        return Err("Combined sources exceed 8 MiB; coverage is incomplete".into());
    }
    let resources = resource_index(documents)?;
    let started = Instant::now();
    let mut result: Option<Value> = None;
    let mut failures = Vec::new();
    let mut sources = Vec::new();
    for (index, document) in documents.iter().enumerate() {
        let source = document["source_uri"]
            .as_str()
            .or_else(|| {
                document["name"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 256)
            })
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Source {}", index + 1));
        sources.push(source.clone());
        let imported = if started.elapsed() > Duration::from_secs(5) {
            Err("Import time limit reached; coverage is incomplete".into())
        } else if document.get("url").is_some() {
            Err("URL fetching is not supported in this slice; coverage is incomplete".into())
        } else if let Some(text) = document["text"].as_str() {
            import_context(
                text,
                document["source_uri"].as_str().unwrap_or(&source),
                document["source_uri"].as_str(),
                &resources,
            )
        } else {
            Err("Missing structured document text; coverage is incomplete".into())
        };
        match imported {
            Ok(mut imported) => {
                if let Some(result) = &mut result {
                    merge_reference_evidence(result, &imported)?;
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
    for error in documents
        .iter()
        .filter_map(|d| d["source_collection_error"].as_str())
    {
        result["coverage"]["complete"] = json!(false);
        result["warnings"]
            .as_array_mut()
            .unwrap()
            .push(json!(error));
    }
    if documents
        .iter()
        .any(|d| d.get("source_provenance").is_some() || d.get("reference_documents").is_some())
    {
        result["source_provenance"] = json!(documents
            .iter()
            .flat_map(|d| d["source_provenance"]
                .as_array()
                .into_iter()
                .flatten()
                .cloned())
            .collect::<Vec<_>>());
        result["coverage"]["reference_documents"] = json!(documents
            .iter()
            .flat_map(|d| d["reference_documents"].as_array().into_iter().flatten())
            .count());
    }
    reconcile(&mut result)?;
    finish(&mut result)?;
    compact_reference_evidence_if_needed(&mut result)?;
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

pub(super) fn reconcile(definition: &mut Value) -> Result<(), String> {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SpecObject {
    PathItem,
    Operation,
    Schema,
    Parameter,
    RequestBody,
    Responses,
    Response,
    Media,
    Header,
    Link,
    Example,
    Callback,
    SecurityScheme,
    Encoding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Position {
    Object(SpecObject),
    Map(SpecObject),
    Array(SpecObject),
    Literal,
}

/// Object member names are grammar only in spec objects, never in user-data maps.
pub(super) fn child_position(object: SpecObject, key: &str) -> Position {
    use Position::{Array, Literal, Map, Object};
    use SpecObject::*;
    if key.starts_with("x-") {
        return Literal;
    }
    match (object, key) {
        (PathItem, method) if METHODS.contains(&method) => Object(Operation),
        (PathItem | Operation, "parameters") => Array(Parameter),
        (Operation, "requestBody") => Object(RequestBody),
        (Operation, "responses") => Object(Responses),
        (Responses, status)
            if status == "default"
                || matches!(
                    status.as_bytes(),
                    [b'1'..=b'5', b'0'..=b'9', b'0'..=b'9'] | [b'1'..=b'5', b'X', b'X']
                ) =>
        {
            Object(Response)
        }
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

pub(super) struct ReferenceTarget {
    pub reference: String,
    pub position: Position,
}

/// Discovery uses the exact same spec-position grammar as canonical resolution.
pub(super) fn reference_targets(
    document: &Value,
    target: Option<(&str, Position)>,
) -> Result<Vec<ReferenceTarget>, String> {
    fn walk(
        doc: &Value,
        value: &Value,
        position: Position,
        depth: usize,
        nodes: &mut usize,
        seen: &mut HashSet<(String, Position)>,
        out: &mut Vec<ReferenceTarget>,
    ) -> Result<(), String> {
        *nodes += 1;
        if depth > 32 || *nodes > 100_000 {
            return Err(
                "Reference discovery depth/node limit reached; coverage is incomplete".into(),
            );
        }
        match position {
            Position::Literal => {}
            Position::Array(kind) => {
                if let Some(items) = value.as_array() {
                    for child in items {
                        walk(
                            doc,
                            child,
                            Position::Object(kind),
                            depth + 1,
                            nodes,
                            seen,
                            out,
                        )?;
                    }
                }
            }
            Position::Map(kind) => {
                if let Some(map) = value.as_object() {
                    for child in map.values() {
                        walk(
                            doc,
                            child,
                            Position::Object(kind),
                            depth + 1,
                            nodes,
                            seen,
                            out,
                        )?;
                    }
                }
            }
            Position::Object(kind) => {
                if let Some(map) = value.as_object() {
                    if kind == SpecObject::Schema
                        && ["$id", "$anchor", "$dynamicRef", "$dynamicAnchor"]
                            .iter()
                            .any(|key| map.contains_key(*key))
                    {
                        return Err("Schema identifier/anchor rebasing is unsupported; coverage is incomplete".into());
                    }
                    if let Some(reference) = map.get("$ref") {
                        if matches!(
                            kind,
                            SpecObject::Operation
                                | SpecObject::Responses
                                | SpecObject::Media
                                | SpecObject::Encoding
                        ) {
                            return Err(
                                "Unsupported ReferenceObject position; coverage is incomplete"
                                    .into(),
                            );
                        }
                        let reference = reference
                            .as_str()
                            .ok_or("Invalid reference; coverage is incomplete")?;
                        if let Some(pointer) = reference.strip_prefix('#') {
                            let pointer = decode_pointer(pointer)?;
                            if seen.insert((pointer.clone(), position)) {
                                let target = doc
                                    .pointer(&pointer)
                                    .ok_or("Unresolved local reference; coverage is incomplete")?;
                                walk(doc, target, position, depth + 1, nodes, seen, out)?;
                            }
                        } else if !out
                            .iter()
                            .any(|edge| edge.reference == reference && edge.position == position)
                        {
                            out.push(ReferenceTarget {
                                reference: reference.to_owned(),
                                position,
                            });
                        }
                    }
                    for (key, child) in map.iter().filter(|(k, _)| k.as_str() != "$ref") {
                        walk(
                            doc,
                            child,
                            child_position(kind, key),
                            depth + 1,
                            nodes,
                            seen,
                            out,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    let mut nodes = 0;
    let mut seen = HashSet::new();
    if let Some((pointer, position)) = target {
        let node = document
            .pointer(pointer)
            .ok_or("Referenced fragment was not found; coverage is incomplete")?;
        walk(document, node, position, 0, &mut nodes, &mut seen, &mut out)?;
    } else {
        for section in ["paths", "webhooks"] {
            if let Some(items) = document[section].as_object() {
                for (_, item) in items
                    .iter()
                    .filter(|(name, _)| section != "paths" || !name.starts_with("x-"))
                {
                    walk(
                        document,
                        item,
                        Position::Object(SpecObject::PathItem),
                        0,
                        &mut nodes,
                        &mut seen,
                        &mut out,
                    )?;
                }
            }
        }
        let schemes = if document["swagger"] == "2.0" {
            &document["securityDefinitions"]
        } else {
            &document["components"]["securitySchemes"]
        };
        walk(
            document,
            schemes,
            Position::Map(SpecObject::SecurityScheme),
            0,
            &mut nodes,
            &mut seen,
            &mut out,
        )?;
    }
    Ok(out)
}

pub(super) fn reference_location(
    base: Option<&str>,
    reference: &str,
) -> Result<(String, String), String> {
    if reference.len() > 2048 {
        return Err("Reference URI exceeds 2048 bytes; coverage is incomplete".into());
    }
    let mut uri = if let Some(base) = base {
        url::Url::parse(base)
            .map_err(|_| "Invalid source base URI")?
            .join(reference)
            .map_err(|_| "Invalid reference URI")?
    } else {
        url::Url::parse(reference).map_err(|_|"Relative external references require a public source base URI; export/upload a complete specification")?
    };
    let pointer = decode_pointer(uri.fragment().unwrap_or(""))?;
    uri.set_fragment(None);
    Ok((uri.to_string(), pointer))
}
fn decode_pointer(fragment: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    let raw = fragment.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'%' {
            let high = raw
                .get(index + 1)
                .and_then(|b| (*b as char).to_digit(16))
                .ok_or("Invalid reference fragment encoding")?;
            let low = raw
                .get(index + 2)
                .and_then(|b| (*b as char).to_digit(16))
                .ok_or("Invalid reference fragment encoding")?;
            bytes.push(((high << 4) | low) as u8);
            index += 3;
        } else {
            bytes.push(raw[index]);
            index += 1;
        }
    }
    let pointer = String::from_utf8(bytes).map_err(|_| "Reference fragment must be UTF-8")?;
    if !pointer.is_empty() && !pointer.starts_with('/') {
        return Err("Named reference anchors are unsupported; use JSON Pointer fragments or export a complete specification".into());
    }
    if pointer
        .as_bytes()
        .windows(2)
        .any(|p| p[0] == b'~' && !b"01".contains(&p[1]))
        || pointer.ends_with('~')
    {
        return Err("Invalid JSON Pointer escape in reference".into());
    }
    Ok(pointer)
}

struct Resource {
    document: Value,
    uri: String,
    hash: String,
}
type Resources = HashMap<String, std::sync::Arc<Resource>>;
fn resource_index(documents: &[Value]) -> Result<Resources, String> {
    let mut index = HashMap::new();
    let mut bytes = 0usize;
    let mut count = 0;
    for doc in documents.iter().chain(
        documents
            .iter()
            .flat_map(|d| d["reference_documents"].as_array().into_iter().flatten()),
    ) {
        let Some(uri) = doc["source_uri"].as_str() else {
            continue;
        };
        let Some(text) = doc["text"].as_str() else {
            continue;
        };
        bytes += text.len();
        count += 1;
        if bytes > MAX_TOTAL_BYTES || count > 32 {
            return Err("Cached reference resource limit exceeded; coverage is incomplete".into());
        }
        let parsed = parse_document_with_limit(text, MAX_SOURCE_BYTES)
            .map_err(|_| "Cached reference resource is not bounded JSON/YAML")?;
        let hash = digest(text.as_bytes());
        if doc.get("hash").is_some_and(|expected| expected != &hash) {
            return Err("Cached source content hash mismatch; coverage is incomplete".into());
        }
        let resource = std::sync::Arc::new(Resource {
            document: parsed,
            uri: uri.to_owned(),
            hash,
        });
        for alias in std::iter::once(uri)
            .chain(doc["original_url"].as_str())
            .chain(
                doc["source_provenance"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|event| {
                        event["original_url"] == doc["original_url"]
                            && event["kind"]
                                == if doc["reference_only"] == true {
                                    "reference"
                                } else {
                                    "primary"
                                }
                    })
                    .filter_map(|event| event["source_uri"].as_str()),
            )
        {
            if index
                .get(alias)
                .is_some_and(|old: &std::sync::Arc<Resource>| old.hash != resource.hash)
            {
                return Err(
                    "Conflicting cached source content for the same URI; coverage is incomplete"
                        .into(),
                );
            }
            index.insert(alias.to_owned(), resource.clone());
        }
    }
    Ok(index)
}
#[derive(Clone, Copy)]
struct Context<'a> {
    document: &'a Value,
    uri: Option<&'a str>,
    source: &'a str,
    hash: &'a str,
}
impl Context<'_> {
    fn evidence(self, pointer: &str) -> Value {
        json!({"source":self.source,"pointer":pointer,"hash":self.hash,"version":self.document["info"]["version"],"source_role":"reference"})
    }
}

const RECURSIVE_SCHEMA: &str =
    "Recursive JSON Schema retained; native execution of this contract is unsupported";

struct ReferenceFrame {
    key: String,
    position: Position,
    schema_depth: usize,
}
struct Resolver<'a> {
    document: &'a Value,
    resources: &'a Resources,
    started: Instant,
    nodes: usize,
    bytes: usize,
    evidence: Vec<Value>,
    diagnostics: Vec<String>,
}
impl Resolver<'_> {
    fn pointer(
        &mut self,
        pointer: &str,
        current: Context<'_>,
        stack: &mut Vec<ReferenceFrame>,
        depth: usize,
        position: Position,
        schema_depth: usize,
    ) -> Option<Value> {
        let key = format!(
            "{}#{pointer}",
            current
                .uri
                .map(|s| format!("uri:{s}"))
                .unwrap_or_else(|| format!("upload:{}", current.source))
        );
        let Some(target) = current.document.pointer(pointer) else {
            self.diagnostics
                .push("Unresolved reference fragment; coverage is incomplete".into());
            return None;
        };
        let boolean_schema = position == Position::Object(SpecObject::Schema)
            && target.is_boolean()
            && self.document["openapi"]
                .as_str()
                .is_some_and(|v| v.starts_with("3.1.") || v.starts_with("3.2."));
        if !target.is_object() && !boolean_schema {
            self.diagnostics.push("Invalid reference target: expected an object (boolean schemas require an OpenAPI 3.1+ schema position); coverage is incomplete".into());
            return None;
        }
        let evidence = current.evidence(pointer);
        if !self.evidence.contains(&evidence) {
            self.evidence.push(evidence);
        }
        if let Some(frame) = stack.iter().find(|frame| frame.key == key) {
            let structural_schema = position == Position::Object(SpecObject::Schema)
                && frame.position == position
                && schema_depth > frame.schema_depth;
            self.diagnostics.push(
                if structural_schema {
                    RECURSIVE_SCHEMA
                } else {
                    "Cyclic reference; coverage is incomplete"
                }
                .into(),
            );
            return None;
        }
        stack.push(ReferenceFrame {
            key,
            position,
            schema_depth,
        });
        let resolved = self.resolve(target, stack, depth + 1, position, current, schema_depth);
        stack.pop();
        Some(resolved)
    }
    fn resolve(
        &mut self,
        value: &Value,
        stack: &mut Vec<ReferenceFrame>,
        depth: usize,
        position: Position,
        current: Context<'_>,
        schema_depth: usize,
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
                            current,
                            schema_depth,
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
                        if matches!(spec_object, Some(SpecObject::Operation | SpecObject::Responses | SpecObject::Media | SpecObject::Encoding)) {
                            self.diagnostics.push("Unsupported reference position; coverage is incomplete".into()); return None;
                        }
                        if let Some(fragment)=reference.strip_prefix('#') {
                            let pointer=match decode_pointer(fragment){Ok(p)=>p,Err(error)=>{self.diagnostics.push(error);return None;}};
                            self.pointer(&pointer,current,stack,depth,position,schema_depth)
                        }else{
                            let (uri,pointer)=match reference_location(current.uri,reference){Ok(target)=>target,Err(error)=>{self.diagnostics.push(format!("{error}; coverage is incomplete"));return None;}};
                            let Some(resource)=self.resources.get(&uri).cloned() else{self.diagnostics.push("External reference source is unavailable; coverage is incomplete".into());return None;};
                            let context=Context{document:&resource.document,uri:Some(&resource.uri),source:&resource.uri,hash:&resource.hash};
                            self.pointer(&pointer,context,stack,depth,position,schema_depth)
                        }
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
                    let structural_schema = position == Position::Object(SpecObject::Schema)
                        && matches!(
                            key.as_str(),
                            "properties" | "items" | "additionalProperties"
                        )
                        && child.is_object();
                    let resolved = self.resolve(
                        child,
                        stack,
                        depth + 1,
                        child_position,
                        current,
                        schema_depth + usize::from(structural_schema),
                    );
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
    import_context(text, source, None, &Resources::new())
}
fn import_context(
    text: &str,
    source: &str,
    source_uri: Option<&str>,
    resources: &Resources,
) -> Result<Value, String> {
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
    let context = Context {
        document: &document,
        uri: source_uri,
        source,
        hash: &hash,
    };
    let mut resolver = Resolver {
        document: &document,
        resources,
        started,
        nodes: 0,
        bytes: 0,
        evidence: vec![],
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
        context,
        0,
    );
    let root_diagnostics = std::mem::take(&mut resolver.diagnostics);
    let mut warnings = root_diagnostics.clone();
    let mut complete = warnings
        .iter()
        .all(|diagnostic| diagnostic == RECURSIVE_SCHEMA);
    let mut operations = Vec::new();
    let mut reference_evidence = serde_json::Map::new();
    let mut indexed_evidence = false;
    let mut output_bytes = 0usize;
    let mut items = VecDeque::new();
    for section in ["paths", "webhooks"] {
        if let Some(paths) = document[section].as_object() {
            for (path, item) in paths {
                if section == "paths" && path.starts_with("x-") {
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
        resolver.evidence.clear();
        resolver.diagnostics.clear();
        let item = resolver.resolve(
            &original_item,
            &mut vec![],
            0,
            Position::Object(SpecObject::PathItem),
            context,
            0,
        );
        if !item.is_object() {
            resolver
                .diagnostics
                .push("Invalid path item; coverage is incomplete".into());
        }
        let references = resolver.evidence.clone();
        let item_diagnostics = resolver.diagnostics.clone();
        if !item_diagnostics.is_empty() {
            if item_diagnostics
                .iter()
                .any(|diagnostic| diagnostic != RECURSIVE_SCHEMA)
            {
                complete = false;
            }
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
                json!({"source":source,"pointer":format!("{pointer}/{method}"),"hash":hash,"version":version,"source_role":"primary"}),
            ];
            evidence.extend(references.iter().cloned());
            let mut entry = json!({"id":id,"documented_id":op["operationId"],"method":method.to_ascii_uppercase(),"path":path,
                "summary":op["summary"].as_str().unwrap_or(""),"read_only":false,
                "parameters":parameters,"request_body":request_body,"effective_servers":effective_servers,
                "effective_security":effective_security,"security_schemes":security_schemes,
                "media_types":{"request":request_media,"response":response_media},
                "operation_kind":if inbound { "inbound" } else { "outbound" },
                "definition_version":version,"documented_contract":op,"diagnostics":diagnostics,"source_evidence":evidence});
            if indexed_evidence {
                intern_operation_evidence(&mut entry, &mut reference_evidence)?;
            }
            output_bytes += serde_json::to_vec(&entry)
                .map_err(|_| "Invalid operation data")?
                .len();
            let registry_bytes = serde_json::to_vec(&reference_evidence)
                .map_err(|_| "Invalid reference evidence")?
                .len();
            if !indexed_evidence && output_bytes.saturating_add(registry_bytes) > MAX_SOURCE_BYTES {
                for operation in &mut operations {
                    intern_operation_evidence(operation, &mut reference_evidence)?;
                }
                intern_operation_evidence(&mut entry, &mut reference_evidence)?;
                indexed_evidence = true;
                output_bytes = operations
                    .iter()
                    .chain(std::iter::once(&entry))
                    .try_fold(0usize, |bytes, operation| {
                        serde_json::to_vec(operation).map(|text| bytes + text.len())
                    })
                    .map_err(|_| "Invalid operation data")?;
            }
            let registry_bytes = serde_json::to_vec(&reference_evidence)
                .map_err(|_| "Invalid reference evidence")?
                .len();
            if output_bytes.saturating_add(registry_bytes) > MAX_DEFINITION_BYTES {
                return Err("Expanded definition exceeds 4 MiB limit; coverage is incomplete; no truncated catalog was returned".into());
            }
            if started.elapsed() > Duration::from_secs(5) {
                return Err("Definition expansion time limit reached; coverage is incomplete; no truncated catalog was returned".into());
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
    if !reference_evidence.is_empty() {
        definition["reference_evidence"] = Value::Object(reference_evidence);
    }
    reconcile(&mut definition)?;
    finish(&mut definition)?;
    compact_reference_evidence_if_needed(&mut definition)?;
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

pub(super) fn finish(definition: &mut Value) -> Result<(), String> {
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
