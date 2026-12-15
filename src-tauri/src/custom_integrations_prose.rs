//! Bounded, data-only evidence admission. Documentation never grants execution.
use super::super::importer::{self, Position, SpecObject};
use super::*;

pub const TEXT_LIMIT: usize = 192 * 1024;
pub const REQUEST_LIMIT: usize = 256 * 1024;
pub const RESPONSE_LIMIT: usize = 64 * 1024;
pub struct Grounded {
    pub definition: Value,
    pub questions: Vec<Value>,
}

pub fn is_prose(document: &Value) -> bool {
    document["kind"] == "prose"
}
pub fn has_prose(documents: &[Value]) -> bool {
    documents.iter().any(is_prose)
}
pub fn attempt_error(documents: &[Value]) -> Option<String> {
    let errors = documents
        .iter()
        .filter_map(|document| document["source_extraction_error"].as_str())
        .collect::<Vec<_>>();
    (!errors.is_empty()).then(|| errors.join("; "))
}
fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
fn visible_text(raw: &str) -> String {
    if !raw.trim_start().starts_with('<') {
        return raw.to_owned();
    }
    let mut output = String::new();
    let mut tag = String::new();
    let mut inside = false;
    let mut ignored: Option<&str> = None;
    for ch in raw.chars() {
        if ch == '<' && !inside {
            inside = true;
            tag.clear();
            continue;
        }
        if inside {
            if ch == '>' {
                inside = false;
                let name = tag
                    .trim()
                    .split_ascii_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ["script", "style"].contains(&name.as_str()) {
                    ignored = if name == "script" {
                        Some("script")
                    } else {
                        Some("style")
                    };
                } else if ignored.is_some_and(|kind| name == format!("/{kind}")) {
                    ignored = None;
                }
                if ignored.is_none() {
                    output.push('\n');
                }
            } else {
                tag.push(ch);
            }
            continue;
        }
        if ignored.is_none() {
            output.push(ch);
        }
    }
    output
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn discovered_links(
    raw: &str,
    base: Option<&str>,
    source_id: &str,
    supplied: &[String],
) -> (Value, bool) {
    static HREF: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?is)\bhref\s*=\s*(?:\"([^\"]*)\"|'([^']*)'|([^\s\"'<>]+))"#)
            .expect("static href matcher")
    });
    static URL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"https?://[^\s\"'<>]+"#).expect("static URL matcher")
    });
    let hrefs = HREF
        .captures_iter(raw)
        .filter_map(|row| (1..=3).find_map(|at| row.get(at).map(|v| v.as_str())));
    let mut links = Vec::new();
    let mut limited = false;
    for (index, target) in hrefs
        .chain(URL.find_iter(raw).map(|m| m.as_str()))
        .enumerate()
    {
        if index >= 64 {
            limited = true;
            break;
        }
        let parsed = base
            .and_then(|base| url::Url::parse(base).ok())
            .and_then(|base| base.join(target).ok())
            .or_else(|| url::Url::parse(target).ok());
        let (label, status) = match parsed {
            Some(mut uri) if uri.scheme() == "https" => {
                let restricted =
                    !uri.username().is_empty() || uri.password().is_some() || uri.query().is_some();
                uri.set_fragment(None);
                let label = super::public_sources::safe_url_label(uri.as_str());
                let status = if !restricted && supplied.contains(&uri.to_string()) {
                    "supplied"
                } else {
                    "outside_supplied_scope"
                };
                (label, status)
            }
            _ => (
                "Unsupported documentation link".to_owned(),
                "blocked_scheme",
            ),
        };
        let entry = json!({"source_id":source_id,"url":label,"status":status});
        if !links.contains(&entry) {
            links.push(entry);
        }
    }
    (json!(links), limited)
}

pub fn request(documents: &mut [Value], message: &str, history: &[Value]) -> Result<Value, String> {
    let supplied = documents
        .iter()
        .filter_map(|d| d["source_uri"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    let mut sources = Vec::new();
    let mut bytes = 0usize;
    for document in documents.iter_mut().filter(|d| is_prose(d)) {
        let raw = document["text"]
            .as_str()
            .ok_or("Prose source has no saved text")?
            .to_owned();
        let pdf = document["name"]
            .as_str()
            .is_some_and(|name| name.to_ascii_lowercase().ends_with(".pdf"))
            || document["source_uri"]
                .as_str()
                .and_then(|uri| url::Url::parse(uri).ok())
                .is_some_and(|uri| uri.path().to_ascii_lowercase().ends_with(".pdf"));
        if pdf || raw.trim_start().starts_with("%PDF-") || raw.contains('\0') {
            return Err(
                "Binary/PDF documentation is unsupported; export UTF-8 text, Markdown or HTML"
                    .into(),
            );
        }
        let text = visible_text(&raw);
        bytes = bytes.saturating_add(text.len());
        if bytes > TEXT_LIMIT {
            return Err("Prose extraction exceeds 192 KiB of source text; all saved sources are retained, not silently truncated. Supply bounded exported documentation.".into());
        }
        let digest = hash(&text);
        let name = document["name"]
            .as_str()
            .unwrap_or("Documentation")
            .to_owned();
        let identity = hash(&format!(
            "{}|{}|{digest}",
            document["source_uri"].as_str().unwrap_or(""),
            name
        ));
        let source_id = format!("prose-{}", &identity[..24]);
        document["source_id"] = json!(source_id);
        document["extraction_hash"] = json!(digest);
        document["extraction_bytes"] = json!(text.len());
        document["source_format"] = json!(if raw.trim_start().starts_with('<') {
            "html_visible_text"
        } else {
            "utf8_text"
        });
        let (links, limited) =
            discovered_links(&raw, document["source_uri"].as_str(), &source_id, &supplied);
        document["unvisited_links"] = links;
        document["discovered_link_limit_reached"] = json!(limited);
        sources.push(json!({"source_id":source_id,"name":name,"text":text,"hash":digest}));
    }
    if sources.is_empty() || sources.len() > 16 {
        return Err("Supply 1–16 bounded prose sources".into());
    }
    let history = history
        .iter()
        .rev()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>();
    let request = json!({"message":message,"history":history,"documents":sources});
    if serde_json::to_vec(&request)
        .map_err(|_| "Invalid prose context")?
        .len()
        > REQUEST_LIMIT
    {
        return Err("Prose extraction request exceeds 256 KiB; saved evidence is retained without truncation".into());
    }
    Ok(request)
}

fn literal(quote: &str, value: &str) -> bool {
    fn word(ch: char) -> bool {
        ch.is_alphanumeric() || "_-/.:{}[]$?&=%#@+".contains(ch)
    }
    if value.is_empty() {
        return false;
    }
    quote.match_indices(value).any(|(at, _)| {
        let end = at + value.len();
        let before = quote[..at].chars().next_back();
        let after = quote[end..].chars().next();
        before.is_none_or(|c| c == '=' || !word(c))
            && after.is_none_or(|c| {
                !word(c)
                    || (c == '.'
                        && quote[end + 1..]
                            .chars()
                            .next()
                            .is_none_or(char::is_whitespace))
            })
    })
}
fn token_exact(quote: &str, value: &str) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || "_.-/".contains(ch);
    !value.is_empty()
        && quote.match_indices(value).any(|(at, _)| {
            let end = at + value.len();
            quote[..at].chars().next_back().is_none_or(|c| !word(c))
                && quote[end..].chars().next().is_none_or(|c| {
                    !word(c)
                        || (c == '.'
                            && quote[end + 1..]
                                .chars()
                                .next()
                                .is_none_or(char::is_whitespace))
                })
        })
}
fn token(quote: &str, value: &str) -> bool {
    token_exact(&quote.to_ascii_lowercase(), &value.to_ascii_lowercase())
}
fn escape(text: &str) -> String {
    text.replace('~', "~0").replace('/', "~1")
}
fn proof(evidence: &[Value], pointer: &str) -> Option<String> {
    let mut at = pointer;
    loop {
        let found = evidence
            .iter()
            .filter(|e| e["pointer"] == at)
            .filter_map(|e| e["quote"].as_str())
            .collect::<Vec<_>>();
        if !found.is_empty() {
            return Some(found.join("\n"));
        }
        let (parent, _) = at.rsplit_once('/')?;
        if parent.is_empty() {
            return None;
        }
        at = parent;
    }
}
fn assertions(value: &Value, pointer: &str, evidence: &[Value]) -> Result<(), String> {
    assertions_at(value, pointer, evidence, None)
}
fn assertions_at(
    value: &Value,
    pointer: &str,
    evidence: &[Value],
    position: Option<Position>,
) -> Result<(), String> {
    let quote = proof(evidence, pointer)
        .ok_or_else(|| format!("Missing exact source evidence for {pointer}"))?;
    match value {
        Value::String(text) => {
            let descriptive = ["description", "summary", "operationId"]
                .iter()
                .any(|key| pointer.ends_with(&format!("/{key}")));
            let auth_type =
                pointer.starts_with("/components/securitySchemes/") && pointer.ends_with("/type");
            let standard = pointer.ends_with("/type")
                || pointer.ends_with("/in")
                || pointer.ends_with("/scheme")
                || pointer.ends_with("/format");
            let supported = if text.starts_with("https://") || text.starts_with("http://") {
                literal(&quote, text)
            } else if auth_type && text == "apiKey" {
                ["apiKey", "API key", "API-key", "API_key"]
                    .iter()
                    .any(|word| token(&quote, word))
            } else if auth_type && text == "oauth2" {
                ["OAuth2", "OAuth 2.0", "OAuth 2"]
                    .iter()
                    .any(|word| token(&quote, word))
            } else if standard {
                token(&quote, text)
            } else {
                token_exact(&quote, text)
            };
            if !descriptive && !(pointer.ends_with("/$ref") && text.starts_with("#/")) && !supported
            {
                return Err(format!("Ungrounded critical literal at {pointer}"));
            }
        }
        Value::Bool(flag) => {
            let q = quote.to_ascii_lowercase();
            let accepted = if pointer.ends_with("/required") {
                if *flag {
                    q.contains("required=true")
                        || (q.contains("required")
                            && !q.contains("not required")
                            && !q.contains("optional"))
                } else {
                    q.contains("required=false")
                        || q.contains("optional")
                        || q.contains("not required")
                }
            } else {
                token(&quote, if *flag { "true" } else { "false" })
            };
            if !accepted {
                return Err(format!("Ungrounded boolean assertion at {pointer}"));
            }
        }
        Value::Number(number) => {
            if !token_exact(&quote, &number.to_string()) {
                return Err(format!("Ungrounded numeric constraint at {pointer}"));
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                assertions_at(
                    item,
                    &format!("{pointer}/{index}"),
                    evidence,
                    position.map(|p| match p {
                        Position::Array(kind) => Position::Object(kind),
                        _ => Position::Literal,
                    }),
                )?;
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if matches!(
                    position,
                    Some(Position::Object(
                        SpecObject::Schema
                            | SpecObject::Parameter
                            | SpecObject::Header
                            | SpecObject::Media
                    ))
                ) && ["example", "examples"].contains(&key.as_str())
                {
                    continue;
                }
                if key == "$ref"
                    && matches!(position, Some(Position::Object(_)))
                    && item
                        .as_str()
                        .is_some_and(|reference| !reference.starts_with("#/"))
                {
                    return Err("Model-derived external references are unvisited sources; supply explicit source URLs or complete exports".into());
                }
                if (pointer.ends_with("/properties") || pointer.ends_with("/scopes"))
                    && !token_exact(&quote, key)
                {
                    return Err(format!("Ungrounded schema/scope name at {pointer}"));
                }
                if pointer.ends_with("/content") && !token(&quote, key) {
                    return Err(format!("Ungrounded media type at {pointer}"));
                }
                if key == "name"
                    && map.get("in") == Some(&json!("header"))
                    && matches!(
                        position,
                        Some(Position::Object(
                            SpecObject::Parameter | SpecObject::SecurityScheme
                        ))
                    )
                {
                    if !item.as_str().is_some_and(|name| token(&quote, name)) {
                        return Err("Ungrounded HTTP header name".into());
                    }
                    continue;
                }
                let child = position.map(|p| match p {
                    Position::Object(kind) => importer::child_position(kind, key),
                    Position::Map(kind) => Position::Object(kind),
                    _ => Position::Literal,
                });
                assertions_at(item, &format!("{pointer}/{}", escape(key)), evidence, child)?;
            }
        }
        Value::Null => {}
    }
    Ok(())
}
fn strip_defaults(value: &mut Value, position: Position) {
    match value {
        Value::Array(items) => {
            for item in items {
                strip_defaults(
                    item,
                    match position {
                        Position::Array(kind) => Position::Object(kind),
                        _ => Position::Literal,
                    },
                );
            }
        }
        Value::Object(map) => {
            if matches!(
                position,
                Position::Object(SpecObject::Schema | SpecObject::Parameter | SpecObject::Header)
            ) {
                for key in ["default", "example", "examples"] {
                    map.remove(key);
                }
            }
            for (key, child) in map {
                strip_defaults(
                    child,
                    match position {
                        Position::Object(kind) => importer::child_position(kind, key),
                        Position::Map(kind) => Position::Object(kind),
                        _ => Position::Literal,
                    },
                );
            }
        }
        _ => {}
    }
}
fn gap(kind: &str, sources: &[String], message: &str) -> Value {
    json!({"kind":kind,"source_ids":sources,"message":message})
}
fn affirmative_anonymous(
    evidence: &[Value],
    pointer: &str,
    request: &Value,
    operation: Option<(&str, &str)>,
) -> bool {
    evidence
        .iter()
        .filter(|row| row["pointer"] == pointer)
        .any(|row| {
            let Some(quote) = row["quote"].as_str() else {
                return false;
            };
            let Some(text) = request["documents"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|doc| doc["source_id"] == row["source_id"])
                .and_then(|doc| doc["text"].as_str())
            else {
                return false;
            };
            let full = text.match_indices(quote).any(|(at, _)| {
                text[..at]
                    .rsplit('\n')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .is_empty()
                    && text[at + quote.len()..]
                        .split('\n')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .is_empty()
            });
            let lower = quote.to_ascii_lowercase();
            if !full
                || [
                    "forbidden",
                    "prohibited",
                    "not permitted",
                    "not allowed",
                    "no anonymous",
                    "does not permit",
                    "must not",
                    "cannot",
                    "requires authentication",
                    "requires http basic",
                    "unless",
                    "except",
                ]
                .iter()
                .any(|word| lower.contains(word))
            {
                return false;
            }
            quote
                .split([';', '\n'])
                .flat_map(|line| line.split(". "))
                .any(|clause| {
                    let lower = clause.to_ascii_lowercase();
                    let positive = [
                        "authentication: none",
                        "no authentication is required",
                        "no authentication required",
                        "authentication is not required",
                        "permits anonymous access",
                        "anonymous access is permitted",
                    ]
                    .iter()
                    .any(|phrase| lower.contains(phrase));
                    let paths = clause
                        .split_whitespace()
                        .map(|word| word.trim_matches(&['`', '\"', '\'', '(', ')', ',', '.'][..]))
                        .filter(|word| word.starts_with('/'))
                        .collect::<Vec<_>>();
                    positive
                        && match operation {
                            Some((method, path)) => {
                                literal(clause, &method.to_ascii_uppercase())
                                    && literal(clause, path)
                                    && paths.iter().all(|found| *found == path)
                                    && ![
                                        "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS",
                                        "TRACE",
                                    ]
                                    .iter()
                                    .any(|other| {
                                        *other != method.to_ascii_uppercase()
                                            && literal(clause, other)
                                    })
                            }
                            None => {
                                paths.is_empty()
                                    && !clause.contains("://")
                                    && !["endpoint", "operation", "route"]
                                        .iter()
                                        .any(|word| lower.contains(word))
                                    && ![
                                        "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS",
                                        "TRACE",
                                    ]
                                    .iter()
                                    .any(|method| literal(clause, method))
                            }
                        }
                })
        })
}
fn security_declaration(
    value: &Value,
    pointer: &str,
    evidence: &[Value],
    request: &Value,
    operation: Option<(&str, &str)>,
) -> Result<bool, String> {
    let alternatives = value
        .as_array()
        .ok_or("Security must remain an explicit documented array")?;
    if alternatives.is_empty() {
        if !affirmative_anonymous(evidence, pointer, request, operation) {
            return Err("Anonymous access needs an affirmative source statement for this exact security scope".into());
        }
        return Ok(false);
    }
    let mut named = false;
    for (index, alternative) in alternatives.iter().enumerate() {
        let requirement = alternative
            .as_object()
            .ok_or("Invalid documented security alternative")?;
        if requirement.is_empty() {
            if !affirmative_anonymous(evidence, &format!("{pointer}/{index}"), request, operation) {
                return Err("Empty security alternatives are not authentication evidence".into());
            }
        } else {
            named = true;
            for scopes in requirement.values() {
                if scopes
                    .as_array()
                    .is_none_or(|items| items.iter().any(|scope| !scope.is_string()))
                {
                    return Err("Invalid documented authentication scopes".into());
                }
            }
        }
    }
    Ok(named)
}

fn source_identity(label: &str) -> String {
    match url::Url::parse(label) {
        Ok(uri) if ["https", "http"].contains(&uri.scheme()) && uri.host_str().is_some() => {
            format!("url:{uri}")
        }
        _ => format!("name:{label}"),
    }
}
fn document_identity(document: &Value) -> String {
    source_identity(
        document["original_url"]
            .as_str()
            .or_else(|| document["source_uri"].as_str())
            .or_else(|| document["name"].as_str())
            .unwrap_or("Uploaded source"),
    )
}
fn prior_identity(previous: &Value, source: &str) -> String {
    let origin = previous["source_provenance"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["kind"] == "primary" && row["source_uri"] == source)
        .and_then(|row| row["original_url"].as_str())
        .unwrap_or(source);
    source_identity(origin)
}
fn primary_evidence<'a>(
    operation: &'a Value,
    previous: &'a Value,
) -> impl Iterator<Item = &'a Value> {
    operation["source_evidence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |row| {
            let Some(source) = row["source"]
                .as_str()
                .filter(|source| *source != "Grounded prose extraction")
            else {
                return false;
            };
            match row["source_role"].as_str() {
                Some("primary") => true,
                Some("reference") => false,
                _ => {
                    // Legacy evidence has no per-row role. Use native primary/reference
                    // inventories; preserve genuinely unknown ownership conservatively.
                    let declared = previous["sources"]
                        .as_array()
                        .is_some_and(|sources| sources.iter().any(|item| item == source))
                        || previous["source_provenance"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|event| {
                                event["kind"] == "primary"
                                    && (event["source_uri"] == source
                                        || event["original_url"] == source)
                            });
                    let reference = previous["source_provenance"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|event| {
                            event["kind"] == "reference"
                                && (event["source_uri"] == source
                                    || event["original_url"] == source)
                        });
                    declared || !reference
                }
            }
        })
}

pub fn ground(
    documents: &[Value],
    request: &Value,
    result: Value,
    previous: Option<&Value>,
) -> Result<Grounded, String> {
    if serde_json::to_vec(&result)
        .map_err(|_| "Invalid extraction result")?
        .len()
        > RESPONSE_LIMIT
    {
        return Err("Prose extraction exceeds 64 KiB; no candidate was accepted".into());
    }
    let map = result.as_object().ok_or("Invalid extraction object")?;
    if map.len() != 6
        || [
            "contract",
            "evidence",
            "auth_status",
            "completeness",
            "gaps",
            "questions",
        ]
        .iter()
        .any(|key| !map.contains_key(*key))
    {
        return Err("Invalid declarative extraction fields".into());
    }
    if result["completeness"] != json!({"kind":"prose_unproven","status":"unknown"}) {
        return Err("Prose cannot assert proven exhaustive coverage".into());
    }
    let source_ids = request["documents"]
        .as_array()
        .ok_or("Missing native source context")?
        .iter()
        .filter_map(|d| d["source_id"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    let evidence = result["evidence"]
        .as_array()
        .filter(|rows| rows.len() <= 512)
        .ok_or("Extraction evidence exceeds bounds")?;
    let mut contract = result["contract"].clone();
    let root = contract
        .as_object()
        .ok_or("Extracted contract must be data-only OpenAPI")?;
    if root.keys().any(|key| {
        ![
            "openapi",
            "info",
            "servers",
            "paths",
            "components",
            "security",
        ]
        .contains(&key.as_str())
    }) || !contract["openapi"]
        .as_str()
        .is_some_and(|v| v.starts_with("3.0."))
    {
        return Err("Extracted contract must be bounded OpenAPI 3.0 data, not executable/policy configuration".into());
    }
    for row in evidence {
        if row.as_object().is_none_or(|m| m.len() != 3) {
            return Err("Invalid evidence record".into());
        }
        let pointer = row["pointer"]
            .as_str()
            .filter(|s| s.starts_with('/') && s.len() <= 2048)
            .ok_or("Invalid evidence pointer")?;
        if contract.pointer(pointer).is_none() {
            return Err("Evidence points outside the candidate contract".into());
        }
        let quote = row["quote"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 2048)
            .ok_or("Evidence quotation exceeds bounds")?;
        let source = request["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["source_id"] == row["source_id"])
            .ok_or("Evidence source is not in the saved scope")?;
        let text = source["text"].as_str().ok_or("Invalid saved source text")?;
        if source["hash"] != hash(text) || !text.contains(quote) {
            return Err("Evidence is not an exact quotation of the saved source snapshot".into());
        }
    }
    let mut gaps = result["gaps"]
        .as_array()
        .filter(|rows| rows.len() <= 64)
        .ok_or("Invalid extraction gaps")?
        .clone();
    for item in &gaps {
        if ![
            "missing_contract",
            "unvisited_link",
            "conflict",
            "unsupported",
            "limit",
        ]
        .contains(&item["kind"].as_str().unwrap_or(""))
            || item["message"]
                .as_str()
                .is_none_or(|s| s.is_empty() || s.len() > 2048)
            || item["source_ids"].as_array().is_none_or(|ids| {
                ids.len() > 16
                    || ids
                        .iter()
                        .any(|id| !source_ids.iter().any(|source| id == source))
            })
        {
            return Err("Invalid source gap evidence".into());
        }
    }
    let status = result["auth_status"]
        .as_str()
        .ok_or("Missing authentication status")?;
    if ![
        "unknown",
        "explicit_none",
        "documented",
        "conflicting",
        "unsupported",
    ]
    .contains(&status)
    {
        return Err("Invalid authentication status".into());
    }
    if let Some(servers) = contract["servers"]
        .as_array()
        .filter(|servers| !servers.is_empty())
    {
        for (index, server) in servers.iter().enumerate() {
            let pointer = format!("/servers/{index}/url");
            let quote = proof(evidence, &pointer)
                .ok_or("API destination requires exact source evidence")?;
            let url = server["url"].as_str().ok_or("Invalid API destination")?;
            if !literal(&quote, url) {
                return Err("Ungrounded API destination".into());
            }
            let parsed = url::Url::parse(url).map_err(|_| "Invalid grounded API destination")?;
            if !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
            {
                return Err("Credential-bearing/parameterized API destinations cannot be copied from documentation".into());
            }
        }
    } else {
        gaps.push(gap(
            "missing_contract",
            &source_ids,
            "Specify the documented API base URL separately from the documentation URL.",
        ));
    }
    if ["documented", "explicit_none"].contains(&status) {
        let mut named = false;
        let root_known = contract.get("security").is_some();
        if root_known {
            named |=
                security_declaration(&contract["security"], "/security", evidence, request, None)?;
            assertions(&contract["security"], "/security", evidence)?;
        }
        for (path, item) in contract["paths"].as_object().into_iter().flatten() {
            for (method, operation) in item.as_object().into_iter().flatten() {
                if let Some(security) = operation.get("security") {
                    let pointer = format!("/paths/{}/{method}/security", escape(path));
                    named |= security_declaration(
                        security,
                        &pointer,
                        evidence,
                        request,
                        Some((method, path)),
                    )?;
                    assertions(security, &pointer, evidence)?;
                } else if !root_known {
                    gaps.push(gap("missing_contract",&source_ids,&format!("Clarify the documented authentication protocol for {} {path}; missing security is not anonymous access.",method.to_ascii_uppercase())));
                }
            }
        }
        if !root_known {
            contract["security"] = Value::Null;
        }
        if status == "explicit_none" && named {
            return Err(
                "An anonymous-only claim conflicts with named authentication scopes".into(),
            );
        }
        if named && !contract["components"]["securitySchemes"].is_object() {
            return Err("Documented auth requires a grounded security scheme".into());
        }
        for (name, scheme) in contract["components"]["securitySchemes"]
            .as_object()
            .into_iter()
            .flatten()
        {
            if scheme.as_object().is_none_or(|map| {
                map.keys().any(|key| {
                    ![
                        "type",
                        "scheme",
                        "name",
                        "in",
                        "flows",
                        "flow",
                        "tokenUrl",
                        "authorizationUrl",
                        "scopes",
                        "bearerFormat",
                        "description",
                        "openIdConnectUrl",
                        "$ref",
                    ]
                    .contains(&key.as_str())
                })
            }) {
                return Err("Authentication assertions cannot contain credential values or executable fields".into());
            }
            assertions_at(
                scheme,
                &format!("/components/securitySchemes/{}", escape(name)),
                evidence,
                Some(Position::Object(SpecObject::SecurityScheme)),
            )?;
        }
    } else {
        contract["security"] = Value::Null;
        for item in contract["paths"]
            .as_object_mut()
            .into_iter()
            .flat_map(|paths| paths.values_mut())
        {
            for operation in item
                .as_object_mut()
                .into_iter()
                .flat_map(|methods| methods.values_mut())
            {
                if operation.get("security").is_some() {
                    operation["security"] = Value::Null;
                }
            }
        }
        gaps.push(gap(if status=="conflicting"{"conflict"}else{"missing_contract"},&source_ids,"Authentication is unknown/conflicting/unsupported. Clarify the documented authentication contract; never paste credentials into chat."));
    }
    // Use native effective authentication membership, never token/key name guesses.
    let preflight = super::super::import_openapi(&contract.to_string())?;
    for operation in preflight["operations"].as_array().into_iter().flatten() {
        for parameter in operation["parameters"].as_array().into_iter().flatten() {
            let protected = super::super::auth::is_auth_parameter(&preflight, operation, parameter)
                || parameter["x-secret"] == true
                || parameter["x-sensitive"] == true
                || parameter["schema"]["writeOnly"] == true
                || parameter["schema"]["x-secret"] == true
                || parameter["schema"]["x-sensitive"] == true
                || matches!(
                    parameter["schema"]["format"].as_str(),
                    Some("password" | "secret")
                );
            if protected
                && ["default", "enum", "example", "examples"]
                    .iter()
                    .any(|key| {
                        parameter.get(*key).is_some() || parameter["schema"].get(*key).is_some()
                    })
            {
                return Err("Authentication/protected values belong in the native form, not extracted defaults or examples".into());
            }
        }
    }
    let paths = contract["paths"]
        .as_object_mut()
        .ok_or("Extraction needs an explicit paths inventory")?;
    let mut found = 0usize;
    for (path, item) in paths {
        let methods = item.as_object_mut().ok_or("Invalid extracted path item")?;
        for (method, operation) in methods {
            if ![
                "get", "head", "post", "put", "patch", "delete", "options", "trace",
            ]
            .contains(&method.as_str())
            {
                return Err(
                    "Unsupported extracted path fields; supply complete structured documentation"
                        .into(),
                );
            }
            let pointer = format!("/paths/{}/{}", escape(path), method);
            if !evidence
                .iter()
                .filter(|row| row["pointer"] == pointer)
                .filter_map(|row| row["quote"].as_str())
                .any(|quote| literal(quote, path) && literal(quote, &method.to_ascii_uppercase()))
            {
                return Err(
                    "HTTP method and exact path require joint evidence in one source quotation"
                        .into(),
                );
            }
            let object = operation
                .as_object_mut()
                .ok_or("Invalid extracted operation")?;
            if object.keys().any(|key| {
                ![
                    "operationId",
                    "summary",
                    "description",
                    "parameters",
                    "requestBody",
                    "responses",
                    "security",
                    "servers",
                    "deprecated",
                    "tags",
                ]
                .contains(&key.as_str())
            }) {
                return Err("Operation contains unsupported authority or executable fields".into());
            }
            strip_defaults(operation, Position::Object(SpecObject::Operation));
            for key in [
                "parameters",
                "requestBody",
                "responses",
                "security",
                "servers",
            ] {
                if let Some(value) = operation.get(key) {
                    let position = match key {
                        "parameters" => Some(Position::Array(SpecObject::Parameter)),
                        "requestBody" => Some(Position::Object(SpecObject::RequestBody)),
                        "responses" => Some(Position::Object(SpecObject::Responses)),
                        _ => None,
                    };
                    assertions_at(value, &format!("{pointer}/{key}"), evidence, position)?;
                }
            }
            if operation.get("responses").is_none() {
                gaps.push(gap(
                    "missing_contract",
                    &source_ids,
                    &format!(
                        "Document the response contract for {} {path}.",
                        method.to_ascii_uppercase()
                    ),
                ));
            }
            found += 1;
        }
    }
    if found == 0 {
        gaps.push(gap("missing_contract",&source_ids,"No grounded operations were found. Supply method/path contracts for the full API scope."));
    }
    let text = serde_json::to_string(&contract).map_err(|_| "Invalid grounded contract")?;
    let candidate_name = "Grounded prose extraction";
    let candidate = json!({"name":candidate_name,"text":text});
    let mut inputs = documents
        .iter()
        .filter(|d| !is_prose(d))
        .cloned()
        .collect::<Vec<_>>();
    inputs.push(candidate);
    let mut definition = super::super::import_openapi_documents(&inputs)?;
    let current_sources = documents
        .iter()
        .filter(|document| !is_prose(document))
        .map(|document| {
            (
                document_identity(document),
                hash(document["text"].as_str().unwrap_or("")),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let previous_structured_incomplete = previous.is_some_and(|old| {
        let incomplete = (old["coverage"]["kind"] != "prose_unproven"
            && old["coverage"]["complete"] == false)
            || old["coverage"]["structured_complete"] == false;
        let unrepresented = old["sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|source| *source != "Grounded prose extraction")
            .any(|source| !current_sources.contains_key(&prior_identity(old, source)));
        let unknown = old["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|operation| {
                operation["prose_grounded"] != true
                    && primary_evidence(operation, old).next().is_none()
            });
        incomplete && (unrepresented || unknown)
    });
    let structured_complete = !previous_structured_incomplete
        && (if inputs.len() == 1 {
            true
        } else {
            super::super::import_openapi_documents(&inputs[..inputs.len() - 1])
                .is_ok_and(|d| d["coverage"]["complete"] == true)
        });
    if definition["coverage"]["complete"] != true {
        gaps.push(gap("missing_contract",&source_ids,"Extracted or structured references remain incomplete; supply a complete bounded contract before activation."));
    }
    if !structured_complete {
        gaps.push(gap("missing_contract",&source_ids,"Structured source/reference coverage remains incomplete; prose acknowledgement cannot bypass it."));
    }
    for operation in definition["operations"].as_array_mut().unwrap() {
        let from_prose = operation["source_evidence"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["source"] == candidate_name));
        if from_prose {
            let structured = operation["source_evidence"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["source"]
                        .as_str()
                        .is_some_and(|source| source != candidate_name)
                })
            });
            // Reconciled structured contracts remain immutable structured inventory.
            if !structured {
                operation["prose_grounded"] = json!(true);
            }
            operation["source_evidence"]
                .as_array_mut()
                .unwrap()
                .extend(evidence.iter().cloned());
        }
    }
    if let Some(previous) = previous {
        importer::merge_reference_evidence(&mut definition, previous)?;
        let mut old = Vec::new();
        let mut superseded = Vec::new();
        for operation in previous["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|op| op["prose_grounded"] != true)
        {
            let primary = primary_evidence(operation, previous).collect::<Vec<_>>();
            let retain = primary.is_empty()
                || primary.iter().any(|row| {
                    !current_sources
                        .contains_key(&prior_identity(previous, row["source"].as_str().unwrap()))
                });
            for row in &primary {
                let identity = prior_identity(previous, row["source"].as_str().unwrap());
                if let Some(replacement) = current_sources.get(&identity) {
                    if row["hash"] != *replacement {
                        let revision = json!({"kind":"structured_revision","status":"superseded","source_identity":identity,"source":row["source"],"previous_hash":row["hash"],"replacement_hash":replacement,"operation_id":operation["id"],"diagnostics":operation["diagnostics"]});
                        if !superseded.contains(&revision) {
                            superseded.push(revision);
                        }
                    }
                }
            }
            if retain {
                old.push(operation.clone());
            }
        }
        definition["operations"].as_array_mut().unwrap().extend(old);
        if !superseded.is_empty() {
            if !definition["source_provenance"].is_array() {
                definition["source_provenance"] = json!([]);
            }
            definition["source_provenance"]
                .as_array_mut()
                .unwrap()
                .extend(superseded);
        }
        for key in [
            "sources",
            "definition_versions",
            "source_provenance",
            "warnings",
        ] {
            for item in previous[key].as_array().into_iter().flatten() {
                if key == "sources"
                    && item.as_str().is_some_and(|source| {
                        current_sources.contains_key(&prior_identity(previous, source))
                    })
                {
                    continue;
                }
                if key == "definition_versions"
                    && item["source"].as_str().is_some_and(|source| {
                        current_sources.contains_key(&prior_identity(previous, source))
                    })
                {
                    continue;
                }
                if key == "warnings" && !previous_structured_incomplete {
                    continue;
                }
                if !definition[key].is_array() {
                    definition[key] = json!([]);
                }
                if !definition[key].as_array().unwrap().contains(item) {
                    definition[key].as_array_mut().unwrap().push(item.clone());
                }
            }
        }
        importer::reconcile(&mut definition)?;
    }
    for operation in definition["operations"].as_array_mut().unwrap() {
        operation["read_only"] = json!(false);
    }
    importer::finish(&mut definition)?;
    if definition["operations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| {
            op["diagnostics"].as_array().is_some_and(|rows| {
                rows.iter().any(|d| {
                    d.as_str()
                        .is_some_and(|s| s.contains("Conflicting") || s.contains("conflict"))
                })
            })
        })
    {
        gaps.push(gap("conflict",&source_ids,"Conflicting documented contracts require explicit clarification; no contract was discarded."));
    }
    let mut questions = result["questions"]
        .as_array()
        .filter(|a| a.len() <= 20)
        .ok_or("Invalid clarification questions")?
        .clone();
    if questions.iter().any(|q| {
        q.as_str()
            .is_none_or(|s| s.trim().is_empty() || s.len() > 2048)
    }) {
        return Err("Invalid clarification question".into());
    }
    for item in &gaps {
        if questions.len() < 20 {
            questions.push(item["message"].clone());
        }
    }
    for question in &mut questions {
        let text = question.as_str().unwrap_or("").to_ascii_lowercase();
        if [
            "password",
            "credential",
            "secret",
            "api key",
            "api_key",
            "apikey",
            "access token",
            "private key",
        ]
        .iter()
        .any(|word| text.contains(word))
        {
            *question=json!("Clarify the documented authentication protocol or missing API contract; use the separate native configuration form for protected values.");
        }
    }
    definition["coverage"]["complete"] = json!(false);
    definition["coverage"]["kind"] = json!("prose_unproven");
    definition["coverage"]["extraction_complete"] = json!(true);
    definition["coverage"]["structured_complete"] = json!(structured_complete);
    definition["coverage"]["blocking_gaps"] = json!(gaps);
    definition["coverage"]["limits"] = json!({"documents":16,"source_text_bytes":TEXT_LIMIT,"request_bytes":REQUEST_LIMIT,"response_bytes":RESPONSE_LIMIT,"discovered_links_per_source":64});
    definition["coverage"]["unvisited_links"] = json!(documents
        .iter()
        .flat_map(|d| d["unvisited_links"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned())
        .collect::<Vec<_>>());
    definition["coverage"]["discovered_link_limit_reached"] = json!(documents
        .iter()
        .any(|d| d["discovered_link_limit_reached"] == true));
    if !definition["source_provenance"].is_array() {
        definition["source_provenance"] = json!([]);
    }
    for source in request["documents"].as_array().unwrap() {
        definition["source_provenance"].as_array_mut().unwrap().push(json!({"kind":"prose","source_id":source["source_id"],"hash":source["hash"],"name":source["name"],"status":"extracted","exhaustiveness":"unknown"}));
    }
    importer::compact_reference_evidence_if_needed(&mut definition)?;
    super::super::validate_definition(&definition)?;
    Ok(Grounded {
        definition,
        questions,
    })
}

pub fn finalize(definition: &mut Value, questions: &mut Vec<Value>) {
    if definition["operations"].as_array().is_some_and(|ops| {
        ops.iter()
            .any(|op| op["prose_grounded"] == true && op["unsupported_reason"].is_string())
    }) {
        let sources = definition["source_provenance"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["kind"] == "prose")
            .filter_map(|row| row["source_id"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        let missing=gap("unsupported",&sources,"Some grounded operations have unsupported required contracts. Resolve the native operation diagnostics; a healthy request cannot authorize an incomplete API contract.");
        if !definition["coverage"]["blocking_gaps"]
            .as_array()
            .is_some_and(|gaps| gaps.contains(&missing))
        {
            definition["coverage"]["blocking_gaps"]
                .as_array_mut()
                .unwrap()
                .push(missing.clone());
        }
        if questions.len() < 20 {
            questions.push(missing["message"].clone());
        }
    }
}
pub fn grounding(definition: &Value) -> Result<Value, String> {
    Ok(
        json!({"digest":critical_digest(definition)?,"extraction_complete":definition["coverage"]["extraction_complete"],"structured_complete":definition["coverage"]["structured_complete"],"blocking_gaps":definition["coverage"]["blocking_gaps"]}),
    )
}
fn critical_digest(definition: &Value) -> Result<String, String> {
    let operations = definition["operations"]
        .as_array()
        .ok_or("Invalid grounded catalog")?
        .iter()
        .map(|op| {
            let mut contract = op.clone();
            for key in [
                "read_only",
                "unsupported_reason",
                "connection_test_without_arguments",
                "summary",
                "endpoint_binding",
            ] {
                contract.as_object_mut().unwrap().remove(key);
            }
            contract
        })
        .collect::<Vec<_>>();
    super::digest(
        &json!({"servers":definition["servers"],"auth":definition["auth"],"operations":operations,"kind":definition["coverage"]["kind"],"complete":definition["coverage"]["complete"],"structured_complete":definition["coverage"]["structured_complete"],"extraction_complete":definition["coverage"]["extraction_complete"],"blocking_gaps":definition["coverage"]["blocking_gaps"]}),
    )
}
pub fn matches_draft(definition: &Value, native: &Value) -> bool {
    native.is_object() && critical_digest(definition).is_ok_and(|digest| native["digest"] == digest)
}
pub fn activation_coverage(
    definition: &Value,
    values: &Value,
    revision: u64,
    native: Option<&Value>,
) -> Result<(), String> {
    let prose = definition["coverage"]["kind"] == "prose_unproven"
        || native.is_some_and(|v| !v.is_null())
        || definition["operations"]
            .as_array()
            .is_some_and(|ops| ops.iter().any(|op| op["prose_grounded"] == true));
    if !prose {
        return if definition["coverage"]["complete"] == false {
            Err("Import coverage is incomplete; resolve source/reference diagnostics before activation".into())
        } else {
            Ok(())
        };
    }
    let native = native
        .filter(|v| v.is_object())
        .ok_or("Prose requires native verified extraction provenance before activation")?;
    if native["digest"] != critical_digest(definition)? {
        return Err(
            "Grounded API contracts changed; re-extract and review the supplied evidence".into(),
        );
    }
    if native["extraction_complete"] != true
        || native["structured_complete"] != true
        || native["blocking_gaps"]
            .as_array()
            .is_none_or(|a| !a.is_empty())
        || definition["operations"]
            .as_array()
            .is_none_or(|a| a.is_empty())
    {
        return Err("Prose has unresolved source/auth/contract/conflict gaps; a healthy test is not completeness proof".into());
    }
    if values["prose_inventory_ack"] != true || values["prose_inventory_revision"] != revision {
        return Err("Explicitly acknowledge that prose inventory exhaustiveness cannot be proven, then configure/test this exact revision".into());
    }
    Ok(())
}
