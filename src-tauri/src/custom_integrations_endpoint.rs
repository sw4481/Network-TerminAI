//! Explicit operator instance binding; never derives product authority from a docs URL.
use super::*;
use std::collections::BTreeMap;

fn group(definition: &Value, operation: &Value) -> Result<Value, String> {
    if let Some(servers) = operation.get("effective_servers") {
        let rows = servers
            .as_array()
            .ok_or("Invalid documented operation server group")?;
        if rows.is_empty()
            || rows
                .iter()
                .any(|row| !row.is_object() || !row["url"].is_string())
        {
            return Err("Missing documented operation servers".into());
        }
        Ok(servers.clone())
    } else {
        let rows = definition["servers"]
            .as_array()
            .ok_or("Invalid documented API servers")?;
        if rows.is_empty() || rows.iter().any(|row| !row.is_string()) {
            return Err("Missing documented API servers".into());
        }
        Ok(json!(rows
            .iter()
            .map(|row| json!({"url":row}))
            .collect::<Vec<_>>()))
    }
}

fn fingerprint(group: &Value) -> String {
    let mut canonical = group.clone();
    canonical.sort_all_objects();
    files::digest(canonical.to_string().as_bytes())
}

fn binding(definition: &Value) -> Result<Option<&serde_json::Map<String, Value>>, String> {
    let Some(value) = definition
        .get("endpoint_binding")
        .filter(|value| !value.is_null())
    else {
        return Ok(None);
    };
    let map = value.as_object().ok_or("Invalid endpoint binding")?;
    if map.keys().any(|key| {
        !["server_scope", "api_base_url", "insecure_http_acknowledged"].contains(&key.as_str())
    }) || value["server_scope"].as_str().is_none_or(|scope| {
        scope.len() != 64
            || !scope
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }) || !value["api_base_url"].is_string()
        || !value["insecure_http_acknowledged"].is_boolean()
    {
        return Err("Endpoint binding needs its documented scope, concrete API base, and HTTP acknowledgement only".into());
    }
    Ok(Some(map))
}

fn api_base(text: &str, plaintext_acknowledged: bool) -> Result<url::Url, String> {
    if text.chars().any(|character| {
        character.is_control() || character.is_whitespace() || "{}\\".contains(character)
    }) {
        return Err("API base must be a concrete unambiguous URL".into());
    }
    let parsed = url::Url::parse(text).map_err(|_| "Invalid concrete API base URL")?;
    if parsed.scheme() != "http" {
        return base_url(text);
    }
    if !plaintext_acknowledged {
        return Err("Plain HTTP requires explicit acknowledgement: credentials and API data will travel without TLS".into());
    }
    // Reuse every existing URL restriction without weakening the HTTPS-only
    // helper shared by documentation, OAuth token endpoints and CA scopes.
    let mut validation = parsed.clone();
    validation
        .set_scheme("https")
        .map_err(|_| "Invalid API base scheme")?;
    base_url(validation.as_str())?;
    Ok(parsed)
}

pub(super) fn validate(definition: &Value) -> Result<(), String> {
    if definition
        .get("endpoint_binding_required")
        .is_some_and(|value| !value.is_boolean())
    {
        return Err("Endpoint binding requirement must be a boolean".into());
    }
    let Some(value) = binding(definition)? else {
        return Ok(());
    };
    api_base(
        value["api_base_url"].as_str().unwrap(),
        value["insecure_http_acknowledged"] == true,
    )?;
    let scope = value["server_scope"].as_str().unwrap();
    if !definition["operations"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|operation| {
            group(definition, operation).is_ok_and(|servers| fingerprint(&servers) == scope)
        })
    {
        return Err(
            "Documented server scope changed; review and confirm the API endpoint again".into(),
        );
    }
    Ok(())
}

pub(super) fn options(definition: &Value) -> Value {
    let mut groups = BTreeMap::<String, (Value, usize)>::new();
    for operation in definition["operations"].as_array().into_iter().flatten() {
        if let Ok(servers) = group(definition, operation) {
            let entry = groups.entry(fingerprint(&servers)).or_insert((servers, 0));
            entry.1 += 1;
        }
    }
    json!(groups
        .into_iter()
        .map(|(scope, (servers, count))| json!({
            "scope":scope, "documented_servers":servers, "operation_count":count
        }))
        .collect::<Vec<_>>())
}

pub(super) fn error(definition: &Value) -> Option<String> {
    if let Err(error) = validate(definition) {
        return Some(error);
    }
    if definition["endpoint_binding_required"] == true
        && definition
            .get("endpoint_binding")
            .is_none_or(Value::is_null)
    {
        return Some("Confirm a concrete API base URL separately from the documentation URL before configuring or executing this catalog".into());
    }
    None
}

pub(super) fn server(definition: &Value, operation: &Value) -> Result<url::Url, String> {
    let servers = group(definition, operation)?;
    if let Some(value) = binding(definition)? {
        if value["server_scope"].as_str() == Some(fingerprint(&servers).as_str()) {
            return api_base(
                value["api_base_url"].as_str().unwrap(),
                value["insecure_http_acknowledged"] == true,
            );
        }
    }
    if definition["endpoint_binding_required"] == true {
        return Err("Confirm the concrete API endpoint for this documented server scope".into());
    }
    let rows = servers.as_array().unwrap();
    if rows.len() != 1 {
        return Err(if operation.get("effective_servers").is_some() {
            "Select one explicit operation server; multiple or unresolved servers are unsupported"
        } else {
            "Select one explicit API server"
        }
        .into());
    }
    if rows[0].get("variables").is_some() {
        return Err("Server variables require later contract support".into());
    }
    base_url(rows[0]["url"].as_str().ok_or("Missing API server")?)
}

pub(super) fn target(
    definition: &Value,
    operation: &Value,
    path: &str,
) -> Result<url::Url, String> {
    let base = server(definition, operation)?;
    // A production HTTP base can reach here only through an acknowledged
    // binding. Legacy loopback HTTP remains restricted to cfg(test) upstream.
    let target = api_base(
        &format!("{}{}", base.as_str().trim_end_matches('/'), path),
        base.scheme() == "http",
    )?;
    if target.origin() != base.origin() {
        return Err("Operation changes the approved API origin".into());
    }
    Ok(target)
}
