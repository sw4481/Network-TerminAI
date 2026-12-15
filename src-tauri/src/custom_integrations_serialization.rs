//! Data-only OAS serializer. Only explicitly implemented styles/schemas execute.
use super::*;
use std::collections::HashMap;

pub(super) const MAX_REQUEST: usize = 256 * 1024;

/// Normalize Swagger body/formData without mutating the inventoried source contract.
pub(super) fn request_body(op: &Value) -> Result<Value, String> {
    if !op["request_body"].is_null() {
        return Ok(op["request_body"].clone());
    }
    let parameters = op["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["in"] == "body" || p["in"] == "formData")
        .collect::<Vec<_>>();
    if parameters.is_empty() {
        return Ok(Value::Null);
    }
    let mut content = json!({});
    let mut encoding = json!({});
    let mut required = false;
    let schema = if parameters.len() == 1 && parameters[0]["in"] == "body" {
        required = parameters[0]["required"] == true;
        parameters[0]["schema"].clone()
    } else {
        let mut properties = json!({});
        let mut names = Vec::new();
        for p in parameters {
            if p["in"] != "formData" || p.get("$ref").is_some() {
                return Err("Mixed or unresolved Swagger body parameters are unsupported".into());
            }
            let name = p["name"].as_str().ok_or("Missing formData name")?;
            if properties.get(name).is_some() {
                return Err("Duplicate formData property".into());
            }
            let mut property = schema(p);
            if p["type"] == "file" {
                property["type"] = json!("string");
                property["format"] = json!("binary");
            }
            if p["type"] == "array" {
                let format = p["collectionFormat"].as_str().unwrap_or("csv");
                if !["csv", "multi"].contains(&format) {
                    return Err("Swagger formData supports csv and multi arrays only; other formats remain inventoried".into());
                }
                encoding[name] = json!({"style":"form", "explode":format == "multi"});
            }
            properties[name] = property;
            if p["required"] == true {
                names.push(name.to_owned());
                required = true;
            }
        }
        json!({"type":"object","properties":properties,"required":names})
    };
    for media in op["media_types"]["request"]
        .as_array()
        .ok_or("Swagger body requires explicit consumes media types")?
    {
        let media = media.as_str().ok_or("Invalid request media type")?;
        content[media] = json!({"schema":schema});
        if encoding.as_object().is_some_and(|map| !map.is_empty()) {
            content[media]["encoding"] = encoding.clone();
        }
    }
    if content.as_object().is_none_or(|c| c.is_empty()) {
        return Err("Swagger body requires explicit consumes media types".into());
    }
    Ok(json!({"required":required,"content":content}))
}
fn binary(schema: &Value) -> bool {
    schema["type"] == "string" && schema["format"] == "binary"
}

pub(super) fn file_operation(op: &Value) -> bool {
    request_body(op).is_ok_and(|body| body["content"].get("multipart/form-data").is_some())
}

pub(super) fn validate_body_contract(op: &Value) -> Result<(), String> {
    let body = request_body(op)?;
    if body.is_null() {
        return Ok(());
    }
    if body.get("required").is_some_and(|v| !v.is_boolean()) {
        return Err("Request body required must be a boolean".into());
    }
    if importer::has_body_reference(&body) {
        return Err("Unresolved request body contract".into());
    }
    let content = body["content"]
        .as_object()
        .filter(|c| !c.is_empty())
        .ok_or("Request body requires documented media types")?;
    for (kind, media) in content {
        if kind == "application/json" {
            if media.get("encoding").is_some() {
                return Err("JSON custom encoding is unsupported".into());
            }
            supported_json_schema(&media["schema"], 0)?;
            continue;
        }
        let multipart = kind == "multipart/form-data";
        if !multipart && kind != "application/x-www-form-urlencoded" {
            return Err(format!(
                "Unsupported request media type {kind}; retained in inventory"
            ));
        }
        if media["schema"]["type"] != "object" {
            return Err("Form bodies require an object schema".into());
        }
        let properties = media["schema"]["properties"]
            .as_object()
            .ok_or("Form bodies require documented properties")?;
        let mut checked_schema = media["schema"].clone();
        for (name, schema) in properties {
            if name.is_empty() || name.len() > 160 || name.chars().any(char::is_control) {
                return Err("Invalid form property name".into());
            }
            if multipart && binary(schema) {
                if schema.get("enum").is_some() || media["schema"].get("enum").is_some() {
                    return Err(
                        "File and file-object enum constraints are unsupported; retained in inventory".into(),
                    );
                }
                checked_schema["properties"][name]
                    .as_object_mut()
                    .unwrap()
                    .remove("format");
            } else {
                let scalar = ["string", "integer", "number", "boolean"];
                if !scalar.contains(&schema["type"].as_str().unwrap_or(""))
                    && !(schema["type"] == "array"
                        && scalar.contains(&schema["items"]["type"].as_str().unwrap_or("")))
                {
                    return Err("Only scalar, scalar-array and multipart binary file properties are supported".into());
                }
            }
        }
        supported_json_schema(&checked_schema, 0)?;
        if let Some(encoding) = media.get("encoding") {
            for (name, encoding) in encoding
                .as_object()
                .ok_or("Invalid form encoding contract")?
            {
                if !properties.contains_key(name)
                    || encoding.as_object().is_none_or(|e| {
                        e.keys().any(|k| {
                            !["style", "explode", "allowReserved", "contentType"]
                                .contains(&k.as_str())
                        })
                    })
                    || encoding.get("style").is_some_and(|v| v != "form")
                    || encoding["allowReserved"] == true
                    || encoding.get("explode").is_some_and(|v| !v.is_boolean())
                {
                    return Err("Unsupported form property encoding".into());
                }
                if let Some(kind) = encoding.get("contentType") {
                    if !multipart
                        || !binary(&properties[name])
                        || !kind.as_str().is_some_and(|v| {
                            [
                                "application/octet-stream",
                                "text/plain",
                                "image/png",
                                "image/jpeg",
                                "application/pdf",
                                "application/zip",
                            ]
                            .contains(&v)
                        })
                    {
                        return Err("Unsupported multipart part content type".into());
                    }
                }
            }
        }
    }
    Ok(())
}
pub(super) struct Body {
    pub bytes: Option<Zeroizing<Vec<u8>>>,
    pub content_type: Option<String>,
    pub public: Value,
    pub serialized: Value,
    pub files: Vec<FileHandle>,
}
pub(super) fn body(
    op: &Value,
    args: &serde_json::Map<String, Value>,
    native: Option<(&Runtime, &ReadBinding)>,
) -> Result<Body, String> {
    let contract = request_body(op)?;
    let Some(value) = args.get("body") else {
        if contract["required"] == true || args.contains_key("content_type") {
            return Err("Operation requires a body for its selected content type".into());
        }
        return Ok(Body {
            bytes: None,
            content_type: None,
            public: Value::Null,
            serialized: Value::Null,
            files: Vec::new(),
        });
    };
    let content = contract["content"]
        .as_object()
        .ok_or("Operation does not declare a request body")?;
    let kind = match args.get("content_type") {
        Some(v) => v
            .as_str()
            .ok_or("content_type must be a documented media-type string")?,
        None if content.len() == 1 => content.keys().next().unwrap(),
        None => return Err("Select one documented content_type for this operation".into()),
    };
    let media = content
        .get(kind)
        .ok_or("Selected content_type is not documented for this operation")?;
    let mut files = Vec::new();
    let mut public = value.clone();
    let mut serialized = Value::Null;
    let mut content_type = kind.to_owned();
    let bytes = if kind == "application/json" {
        validate_json_input(value, &media["schema"], 0)?;
        serde_json::to_vec(value).map_err(|_| "Invalid JSON body")?
    } else {
        if media["schema"]["properties"]
            .as_object()
            .is_none_or(|properties| properties.values().all(|schema| !binary(schema)))
        {
            validate_json_input(value, &media["schema"], 0)?;
        }
        let object = value.as_object().ok_or("Form body must be an object")?;
        for name in media["schema"]["required"].as_array().into_iter().flatten() {
            if !object.contains_key(name.as_str().ok_or("Invalid required form property")?) {
                return Err("Missing required form property".into());
            }
        }
        let multipart = kind == "multipart/form-data";
        let boundary = format!("terminai-{}", uuid::Uuid::new_v4().simple());
        let mut parts = Zeroizing::new(Vec::new());
        let mut public_parts = String::new();
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        for (name, value) in object {
            let schema = media["schema"]["properties"]
                .get(name)
                .ok_or("Unknown form property")?;
            let mut prefix = format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"",
                name.replace('\\', "\\\\").replace('"', "\\\"")
            );
            if multipart && binary(schema) {
                let file = value.as_object().filter(|map| map.len() == 1).and_then(|map| map.get("file_handle")).and_then(Value::as_str).ok_or("File input requires only an approved native file_handle; paths and file bytes are not accepted")?;
                let (runtime, binding) =
                    native.ok_or("File uploads require native run authority and exact approval")?;
                let (metadata, bytes) = runtime.file_bytes(binding, file)?;
                let part_type = media["encoding"][name]["contentType"]
                    .as_str()
                    .unwrap_or("application/octet-stream");
                prefix.push_str(&format!(
                    "; filename=\"{}\"\r\nContent-Type: {part_type}\r\n\r\n",
                    metadata.filename.replace('\\', "\\\\").replace('"', "\\\"")
                ));
                parts.extend_from_slice(prefix.as_bytes());
                parts.extend_from_slice(&bytes);
                parts.extend_from_slice(b"\r\n");
                public_parts.push_str(&prefix);
                public_parts.push_str(&format!(
                    "[native file: {} bytes; sha256 {}]\r\n",
                    metadata.size, metadata.sha256
                ));
                public[name] = json!({"file_handle":metadata.id,"filename":metadata.filename,"size":metadata.size,"sha256":metadata.sha256});
                files.push(metadata);
            } else {
                validate_json_input(value, schema, 0)?;
                let values = if let Some(values) = value.as_array() {
                    values.iter().map(scalar).collect::<Result<Vec<_>, _>>()?
                } else {
                    vec![scalar(value)?]
                };
                let values = if value.is_array() && media["encoding"][name]["explode"] == false {
                    vec![values.join(",")]
                } else {
                    values
                };
                for value in values {
                    if multipart {
                        let part = format!("{prefix}\r\n\r\n{value}\r\n");
                        parts.extend_from_slice(part.as_bytes());
                        public_parts.push_str(&part);
                    } else {
                        form.append_pair(name, &value);
                    }
                }
            }
            if parts.len() > MAX_REQUEST {
                return Err("Request exceeds 256 KiB including multipart framing".into());
            }
        }
        if multipart {
            let suffix = format!("--{boundary}--\r\n");
            parts.extend_from_slice(suffix.as_bytes());
            public_parts.push_str(&suffix);
            content_type = format!("multipart/form-data; boundary={boundary}");
            serialized = json!(public_parts);
            parts.to_vec()
        } else {
            form.finish().into_bytes()
        }
    };
    if bytes.len() > MAX_REQUEST {
        return Err("Request exceeds 256 KiB including serialization/framing".into());
    }
    if serialized.is_null() {
        serialized =
            json!(std::str::from_utf8(&bytes).map_err(|_| "Invalid textual request encoding")?);
    }
    Ok(Body {
        bytes: Some(Zeroizing::new(bytes)),
        content_type: Some(content_type),
        public,
        serialized,
        files,
    })
}

pub(super) fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
fn scalar(value: &Value) -> Result<String, String> {
    match value {
        Value::String(s) if s.len() <= 4096 && !s.chars().any(char::is_control) => Ok(s.clone()),
        Value::Bool(_) | Value::Number(_) => Ok(value.to_string()),
        _ => Err("Parameter requires a bounded string, boolean or number".into()),
    }
}
pub(super) fn schema(p: &Value) -> Value {
    if p["schema"].is_object() {
        p["schema"].clone()
    } else {
        let mut s = json!({});
        for k in [
            "type",
            "items",
            "enum",
            "format",
            "default",
            "minimum",
            "maximum",
            "exclusiveMinimum",
            "exclusiveMaximum",
            "minLength",
            "maxLength",
            "pattern",
            "minItems",
            "maxItems",
            "uniqueItems",
            "multipleOf",
            "additionalProperties",
        ] {
            if let Some(v) = p.get(k) {
                s[k] = v.clone();
            }
        }
        s
    }
}
fn style(p: &Value) -> Result<(&str, bool), String> {
    let location = p["in"].as_str().ok_or("Missing parameter location")?;
    let collection = match p.get("collectionFormat") {
        Some(value) => Some(value.as_str().ok_or("Invalid Swagger collectionFormat")?),
        None if p["type"] == "array" => Some("csv"),
        None => None,
    };
    if let Some(format) = collection {
        if p.get("style").is_some() || p.get("explode").is_some() {
            return Err("Mixed Swagger/OpenAPI parameter encoding is unsupported".into());
        }
        return match format {
            "csv" => Ok(("csv", false)),
            "ssv" if location == "query" => Ok(("spaceDelimited", false)),
            "pipes" if location == "query" => Ok(("pipeDelimited", false)),
            "tsv" if location == "query" => Ok(("tsv", false)),
            "multi" if location == "query" => Ok(("form", true)),
            _ => Err("Unsupported Swagger collectionFormat".into()),
        };
    }
    let style = p["style"].as_str().unwrap_or(if location == "query" {
        "form"
    } else {
        "simple"
    });
    let explode = p["explode"].as_bool().unwrap_or(style == "form");
    if match location {
        "path" => ["simple", "label", "matrix"].contains(&style),
        "query" => ["form", "spaceDelimited", "pipeDelimited", "deepObject"].contains(&style),
        "header" => style == "simple",
        _ => false,
    } {
        Ok((style, explode))
    } else {
        Err("Unsupported documented parameter style/location".into())
    }
}
pub(super) fn parameters<'a>(definition: &Value, op: &'a Value) -> Result<Vec<&'a Value>, String> {
    if !op["parameters"].is_null() && !op["parameters"].is_array() {
        return Err("Invalid documented operation parameters".into());
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in op["parameters"].as_array().into_iter().flatten() {
        if auth::is_auth_parameter(definition, op, p)
            || ["body", "formData"].contains(&p["in"].as_str().unwrap_or(""))
        {
            continue;
        }
        let name = p["name"].as_str().ok_or("Missing parameter name")?;
        let loc = p["in"].as_str().ok_or("Missing parameter location")?;
        if !["path", "query", "header"].contains(&loc)
            || name.is_empty()
            || name.len() > 160
            || builder::sensitive_name(loc, name)
            || p.get("$ref").is_some()
            || p.get("content").is_some()
            || p["allowReserved"] == true
            || p["x-secret"] == true
            || p["x-sensitive"] == true
            || p.get("required").is_some_and(|v| !v.is_boolean())
            || p.get("explode").is_some_and(|v| !v.is_boolean())
            || p.get("style").is_some_and(|v| !v.is_string())
            || p.get("allowReserved").is_some_and(|v| !v.is_boolean())
        {
            return Err("Unsupported or protected documented parameter".into());
        }
        if loc == "header" {
            reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| "Invalid documented header")?;
        }
        if loc == "path"
            && (p["required"] != true
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
        {
            return Err("Path parameters must be required with simple names".into());
        }
        if !seen.insert((
            loc.to_owned(),
            if loc == "header" {
                name.to_ascii_lowercase()
            } else {
                name.to_owned()
            },
        )) {
            return Err("Duplicate documented parameter".into());
        }
        let s = schema(p);
        if s["x-secret"] == true || s["x-sensitive"] == true || s["writeOnly"] == true {
            return Err("Secret operation parameters require native credential ownership".into());
        }
        supported_json_schema(&s, 0)?;
        let kind = s["type"]
            .as_str()
            .ok_or("Parameter requires a documented type")?;
        let (style, explode) = style(p)?;
        if p.get("collectionFormat").is_some() && kind != "array" {
            return Err("Swagger collectionFormat requires an array schema".into());
        }
        if kind == "array" {
            if !["string", "integer", "number", "boolean"]
                .contains(&s["items"]["type"].as_str().unwrap_or(""))
                || style == "deepObject"
                || (["spaceDelimited", "pipeDelimited", "tsv"].contains(&style) && explode)
            {
                return Err("Unsupported parameter array contract".into());
            }
        } else if kind == "object" {
            if !["simple", "label", "matrix", "form", "deepObject"].contains(&style)
                || (style == "deepObject" && !explode)
                || s["properties"].as_object().is_none_or(|m| {
                    m.values().any(|v| {
                        !["string", "integer", "number", "boolean"]
                            .contains(&v["type"].as_str().unwrap_or(""))
                    })
                })
            {
                return Err("Only documented flat object parameters are supported".into());
            }
        } else if !["string", "integer", "number", "boolean"].contains(&kind)
            || ["spaceDelimited", "pipeDelimited", "tsv", "deepObject"].contains(&style)
        {
            return Err("Unsupported parameter type/style".into());
        }
        out.push(p);
    }
    Ok(out)
}
fn matches_path(template: &str, actual: &str) -> bool {
    let template = template.split('/').collect::<Vec<_>>();
    let actual = actual.split('/').collect::<Vec<_>>();
    template.len() == actual.len()
        && template.into_iter().zip(actual).all(|(template, actual)| {
            let mut literals = Vec::new();
            let mut rest = template;
            while let Some((before, after)) = rest.split_once("%7B") {
                let Some((_, tail)) = after.split_once("%7D") else {
                    return false;
                };
                literals.push(before);
                rest = tail;
            }
            literals.push(rest);
            let Some(mut remaining) = actual.strip_prefix(literals[0]) else {
                return false;
            };
            if literals.len() == 1 {
                return remaining.is_empty();
            }
            for literal in &literals[1..literals.len() - 1] {
                let Some(index) = remaining.find(literal) else {
                    return false;
                };
                remaining = &remaining[index + literal.len()..];
            }
            remaining.ends_with(literals[literals.len() - 1])
        })
}

/// Concrete paths take precedence over templates. A template grant must never
/// select a separately documented static or intersecting template contract.
pub(super) fn check_resolved_route(
    definition: &Value,
    selected: &Value,
    target: &url::Url,
) -> Result<(), String> {
    if !operation_target(definition, selected)?
        .path()
        .contains("%7B")
    {
        return Ok(());
    }
    for other in definition["operations"].as_array().into_iter().flatten() {
        if other["id"] == selected["id"]
            || other["method"] != selected["method"]
            || other["operation_kind"] == "inbound"
        {
            continue;
        }
        if operation_target(definition, other).is_ok_and(|candidate| {
            candidate.origin() == target.origin() && matches_path(candidate.path(), target.path())
        }) {
            return Err("Resolved path selects another documented operation; use its operation ID and native approval contract".into());
        }
    }
    Ok(())
}

pub(super) fn target_identity(target: &url::Url) -> String {
    let mut result = target.origin().ascii_serialization();
    let mut rest = target.path();
    while let Some((before, after)) = rest.split_once("%7B") {
        let Some((_, tail)) = after.split_once("%7D") else {
            break;
        };
        result.push_str(before);
        result.push_str("%7B_%7D");
        rest = tail;
    }
    result.push_str(rest);
    result
}

pub(super) fn template_path(op: &Value) -> Result<String, String> {
    let path = op["path"].as_str().ok_or("Invalid operation path")?;
    let mut result = String::new();
    let mut rest = path;
    while let Some((before, after)) = rest.split_once('{') {
        if before.contains('}') {
            return Err("Unbalanced path template".into());
        }
        result.push_str(before);
        let (name, tail) = after.split_once('}').ok_or("Unbalanced path template")?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            || !op["parameters"].as_array().is_some_and(|ps| {
                ps.iter()
                    .any(|p| p["in"] == "path" && p["name"] == name && p["required"] == true)
            })
        {
            return Err("Path template lacks a required documented parameter".into());
        }
        result.push_str(&format!("%7B{name}%7D"));
        rest = tail;
    }
    if rest.contains('}') {
        return Err("Unbalanced path template".into());
    }
    result.push_str(rest);
    Ok(result)
}
pub(super) fn inputs(
    definition: &Value,
    op: &Value,
    args: &serde_json::Map<String, Value>,
    values: &Value,
    mut url: url::Url,
) -> Result<(url::Url, reqwest::header::HeaderMap), String> {
    let parameters = parameters(definition, op)?;
    let mut operation_path = url.clone();
    operation_path.set_path(&template_path(op)?);
    let template = operation_path.path().to_owned();
    let base_prefix = url
        .path()
        .strip_suffix(&template)
        .ok_or("Operation path no longer matches its approved server")?
        .to_owned();
    let mut path_values = HashMap::new();
    let (mut headers, fixed_query) = builder::fixed_inputs(definition, op, values)?;
    let fixed = fixed_query.iter().cloned().collect::<HashMap<_, _>>();
    let mut query = Vec::<String>::new();
    let mut query_owners = HashMap::new();
    let protected_query = auth::carriers(definition, op)?
        .into_iter()
        .filter(|(location, _)| location == "query")
        .map(|(_, name)| encode(&name))
        .collect::<HashSet<_>>();
    for (k, v) in &fixed_query {
        query.push(format!("{}={}", encode(k), encode(v)));
        query_owners.insert(encode(k), k.clone());
    }
    for (arg, loc) in [("path", "path"), ("query", "query"), ("headers", "header")] {
        let supplied = match args.get(arg) {
            Some(v) => Some(v.as_object().ok_or("Parameter arguments must be objects")?),
            None => None,
        };
        if let Some(map) = supplied {
            let mut names = HashSet::new();
            for key in map.keys() {
                if loc == "header" && !names.insert(key.to_ascii_lowercase()) {
                    return Err("Duplicate case-insensitive header argument".into());
                }
                if !parameters.iter().any(|p| {
                    p["in"] == loc
                        && p["name"].as_str().is_some_and(|n| {
                            if loc == "header" {
                                n.eq_ignore_ascii_case(key)
                            } else {
                                n == key
                            }
                        })
                }) {
                    return Err("Unknown, protected or authentication-owned parameter".into());
                }
            }
        }
        for p in parameters.iter().filter(|p| p["in"] == loc) {
            let name = p["name"].as_str().unwrap();
            let value = supplied.and_then(|map| {
                map.iter()
                    .find(|(k, _)| {
                        if loc == "header" {
                            name.eq_ignore_ascii_case(k)
                        } else {
                            name == k.as_str()
                        }
                    })
                    .map(|(_, v)| v)
            });
            let is_fixed = if loc == "header" {
                headers.contains_key(name)
            } else {
                fixed.contains_key(name)
            };
            if is_fixed {
                if value.is_some() {
                    return Err("Model cannot override a native settings binding".into());
                }
                continue;
            }
            let s = schema(p);
            let value = value.or_else(|| s.get("default"));
            let Some(value) = value else {
                if p["required"] == true {
                    return Err("Missing required documented parameter".into());
                }
                continue;
            };
            validate_json_input(value, &s, 0)?;
            let (style, explode) = style(p)?;
            let enc = |v: &Value| -> Result<String, String> {
                let s = scalar(v)?;
                Ok(if loc == "header" { s } else { encode(&s) })
            };
            let n = encode(name);
            let elements = if let Some(array) = value.as_array() {
                array.iter().map(enc).collect::<Result<Vec<_>, _>>()?
            } else if let Some(obj) = value.as_object() {
                if obj.keys().any(|k| s["properties"].get(k).is_none()) {
                    return Err("Unknown object parameter property".into());
                }
                obj.iter()
                    .map(|(k, v)| {
                        let k = if loc == "header" {
                            k.clone()
                        } else {
                            encode(k)
                        };
                        Ok(if explode {
                            format!("{k}={}", enc(v)?)
                        } else {
                            format!("{k},{}", enc(v)?)
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?
            } else {
                vec![enc(value)?]
            };
            if loc == "query" {
                let start = query.len();
                if style == "deepObject" {
                    for (k, v) in value.as_object().ok_or("deepObject requires an object")? {
                        query.push(format!("{n}%5B{}%5D={}", encode(k), enc(v)?));
                    }
                } else if explode && value.is_object() {
                    query.extend(elements);
                } else if explode && value.is_array() {
                    query.extend(elements.into_iter().map(|v| format!("{n}={v}")));
                } else {
                    let sep = match style {
                        "spaceDelimited" => "%20",
                        "pipeDelimited" => "|",
                        "tsv" => "%09",
                        _ => ",",
                    };
                    query.push(format!("{n}={}", elements.join(sep)));
                }
                for pair in &query[start..] {
                    let key = pair
                        .split_once('=')
                        .map(|(key, _)| key)
                        .ok_or("Invalid serialized query")?;
                    if protected_query.contains(key)
                        || query_owners.get(key).is_some_and(|owner| owner != name)
                    {
                        return Err("Serialized query collides with a native, authentication or documented parameter binding".into());
                    }
                    query_owners.insert(key.to_owned(), name.to_owned());
                }
            } else {
                let text = match style {
                    "label" => format!(".{}", elements.join(if explode { "." } else { "," })),
                    "matrix" => {
                        if explode && value.is_object() {
                            format!(";{}", elements.join(";"))
                        } else if explode && value.is_array() {
                            elements.iter().map(|v| format!(";{n}={v}")).collect()
                        } else {
                            format!(";{n}={}", elements.join(","))
                        }
                    }
                    _ => elements.join(","),
                };
                if loc == "header" {
                    headers.insert(
                        reqwest::header::HeaderName::from_bytes(name.as_bytes())
                            .map_err(|_| "Invalid header name")?,
                        reqwest::header::HeaderValue::from_str(&text)
                            .map_err(|_| "Invalid header value")?,
                    );
                } else {
                    if !template.contains(&format!("%7B{name}%7D")) {
                        return Err("Path parameter is absent from documented path".into());
                    }
                    path_values.insert(name.to_owned(), text);
                }
            }
        }
    }
    // Render only original operation slots once. Inserted argument data and the
    // approved server prefix are never scanned as templates.
    let mut path = base_prefix;
    let mut rest = template.as_str();
    while let Some((before, after)) = rest.split_once("%7B") {
        let (name, tail) = after.split_once("%7D").ok_or("Unbalanced path template")?;
        path.push_str(before);
        path.push_str(path_values.get(name).ok_or("Unbound path template")?);
        rest = tail;
    }
    path.push_str(rest);
    if path
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        return Err("Path substitution would escape the documented path".into());
    }
    url.set_path(&path);
    if url.path() != path {
        return Err("Path substitution changed the canonical contract".into());
    }
    if !query.is_empty() {
        url.set_query(Some(&query.join("&")));
    }
    if url.as_str().len() > 64 * 1024 {
        return Err("Serialized parameters exceed 64 KiB".into());
    }
    Ok((url, headers))
}
