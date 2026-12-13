//! Native-only authentication metadata and zeroizing credential payloads.
//! No executor, hook, model argument or document can supply credential values.
use super::*;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Kind {
    None,
    Basic,
    Key {
        name: String,
        location: String,
    },
    Bearer,
    OAuth {
        token_url: String,
        scopes: Vec<String>,
    },
}
#[derive(Clone)]
pub(super) struct Choice {
    pub index: usize,
    pub id: Option<String>,
    pub kind: Option<Kind>,
    pub required_scopes: Vec<String>,
    pub reason: Option<String>,
    pub scheme_ids: Vec<String>,
}
#[derive(Clone)]
pub(super) struct Plan {
    pub id: Option<String>,
    pub kind: Kind,
    pub oauth: Value,
}
impl Plan {
    pub fn fields(&self) -> &[&str] {
        fields(&self.kind)
    }
}
fn fields(kind: &Kind) -> &'static [&'static str] {
    match kind {
        Kind::None => &[],
        Kind::Basic => &["username", "password"],
        Kind::Key { .. } => &["api_key"],
        Kind::Bearer => &["token"],
        Kind::OAuth { .. } => &["client_id", "client_secret"],
    }
}
fn scheme_map<'a>(definition: &'a Value, op: &'a Value) -> &'a Value {
    op.get("security_schemes")
        .unwrap_or(&definition["security_schemes"])
}
fn effective<'a>(definition: &'a Value, op: &'a Value) -> Option<&'a Value> {
    op.get("effective_security")
        .or_else(|| op.get("security"))
        .or_else(|| definition.get("security"))
}
fn origin_text(url: &url::Url) -> String {
    url.origin().ascii_serialization()
}
fn server(definition: &Value, op: &Value) -> Result<url::Url, String> {
    let raw = if let Some(servers) = op.get("effective_servers") {
        let entries = servers
            .as_array()
            .filter(|a| a.len() == 1)
            .ok_or("Select one explicit operation server")?;
        entries[0]["url"]
            .as_str()
            .ok_or("Missing operation server")?
    } else {
        let entries = definition["servers"]
            .as_array()
            .filter(|a| a.len() == 1)
            .ok_or("Select one explicit API server")?;
        entries[0].as_str().ok_or("Missing API server")?
    };
    base_url(raw)
}
fn scope_values(value: &Value) -> Result<Vec<String>, String> {
    value
        .as_array()
        .ok_or("OAuth scopes must be an array")?
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 256
                        && s.bytes()
                            .all(|b| (33..=126).contains(&b) && b != b'"' && b != b'\\')
                })
                .map(str::to_owned)
                .ok_or_else(|| "Invalid OAuth scope name".into())
        })
        .collect()
}
fn api_key_carrier(raw: &Value) -> Result<(String, String), String> {
    let location = raw["in"]
        .as_str()
        .filter(|p| ["header", "query", "cookie"].contains(p))
        .ok_or("Unknown documented API-key carrier location")?;
    let name = raw["name"]
        .as_str()
        .filter(|n| !n.is_empty() && n.len() <= 160 && !n.chars().any(char::is_control))
        .ok_or("Invalid documented API-key carrier name")?;
    if location != "query" {
        HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| "Invalid API-key header/cookie name")?;
    }
    Ok((location.into(), name.into()))
}
fn declared_kind(definition: &Value, op: &Value, raw: &Value) -> Result<Kind, String> {
    match (
        raw["type"].as_str(),
        raw["scheme"].as_str().map(str::to_ascii_lowercase),
    ) {
        (Some("basic"), _) => Ok(Kind::Basic),
        (Some("http"), Some(scheme)) if scheme == "basic" => Ok(Kind::Basic),
        (Some("http"), Some(scheme)) if scheme == "bearer" => Ok(Kind::Bearer),
        (Some("apiKey"), _) => {
            let (location, name) = api_key_carrier(raw)?;
            if location == "cookie" {
                return Err("API keys support header/query execution only; cookie authentication is unsupported".into());
            }
            if location == "header" {
                let header = HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| "Invalid API-key header")?;
                if [
                    "host",
                    "cookie",
                    "set-cookie",
                    "proxy-authorization",
                    "connection",
                    "content-length",
                    "content-type",
                    "transfer-encoding",
                    "upgrade",
                    "expect",
                    "te",
                    "trailer",
                    "forwarded",
                    "referer",
                    "origin",
                    "accept-encoding",
                ]
                .contains(&header.as_str())
                {
                    return Err("API-key name cannot control transport or cookies".into());
                }
            }
            Ok(Kind::Key {
                name: name.into(),
                location: location.into(),
            })
        }
        (Some("oauth2"), _) => {
            let flow = if raw["flows"]["clientCredentials"].is_object() {
                &raw["flows"]["clientCredentials"]
            } else if raw["flow"] == "application" {
                raw
            } else {
                return Err("Only OAuth2 client_credentials/application is supported; interactive flows are unsupported".into());
            };
            let token = flow["tokenUrl"]
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 2048
                        && !s
                            .chars()
                            .any(|c| c.is_control() || c.is_whitespace() || "{}\\".contains(c))
                })
                .ok_or(
                    "Only an explicit documented OAuth2 client_credentials token URL is supported",
                )?;
            let token = match url::Url::parse(token) {
                Ok(url) => base_url(url.as_str())?,
                Err(url::ParseError::RelativeUrlWithoutBase) => base_url(
                    server(definition, op)?
                        .join(token)
                        .map_err(|_| "Invalid relative token URL")?
                        .as_str(),
                )?,
                Err(_) => return Err("Invalid documented token URL".into()),
            };
            let scopes = flow["scopes"]
                .as_object()
                .ok_or("Documented OAuth scopes must be an object")?
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            scope_values(&json!(scopes))?;
            Ok(Kind::OAuth {
                token_url: token.to_string(),
                scopes,
            })
        }
        _ => Err("Unsupported authentication scheme or OAuth flow; no anonymous fallback".into()),
    }
}

pub(super) fn choices(definition: &Value, op: &Value) -> Vec<Choice> {
    let legacy = || {
        let kind = match definition["auth"]["type"].as_str() {
            Some("basic") => Some(Kind::Basic),
            Some("none") => Some(Kind::None),
            _ => None,
        };
        let id = if matches!(kind, Some(Kind::Basic)) {
            Some("basic".to_owned())
        } else {
            None
        };
        vec![Choice {
            index: 0,
            scheme_ids: id.iter().cloned().collect(),
            id,
            required_scopes: vec![],
            reason: kind
                .is_none()
                .then(|| "Unsupported authentication declaration".into()),
            kind,
        }]
    };
    let Some(security) = effective(definition, op) else {
        return legacy();
    };
    if security.is_null() {
        return vec![Choice { index: 0, id: None, scheme_ids: vec![], kind: None, required_scopes: vec![], reason: Some("Authentication is unspecified or malformed; document explicit anonymous security instead of assuming no authentication".into()) }];
    }
    if security.as_array().is_some_and(|a| a.is_empty()) {
        return vec![Choice {
            index: 0,
            id: None,
            scheme_ids: vec![],
            kind: Some(Kind::None),
            required_scopes: vec![],
            reason: None,
        }];
    }
    let Some(requirements) = security.as_array() else {
        return vec![Choice {
            index: 0,
            id: None,
            scheme_ids: vec![],
            kind: None,
            required_scopes: vec![],
            reason: Some("Malformed effective security requirements".into()),
        }];
    };
    requirements
        .iter()
        .enumerate()
        .map(|(index, requirement)| {
            let mut choice = Choice {
                index,
                id: None,
                scheme_ids: requirement
                    .as_object()
                    .map(|r| r.keys().cloned().collect())
                    .unwrap_or_default(),
                kind: None,
                required_scopes: vec![],
                reason: None,
            };
            let parsed = (|| {
                let entries = requirement
                    .as_object()
                    .ok_or("Malformed security alternative")?;
                if entries.is_empty() {
                    return Ok(Kind::None);
                }
                if entries.len() != 1 {
                    return Err("Combined AND authentication requirements are unsupported".into());
                }
                let (id, scopes) = entries.iter().next().unwrap();
                choice.id = Some(id.clone());
                let raw = scheme_map(definition, op)
                    .get(id)
                    .ok_or("Referenced security scheme is unavailable")?;
                let kind = declared_kind(definition, op, raw)?;
                let required = scope_values(scopes)?;
                match &kind {
                    Kind::OAuth { scopes, .. } if required.iter().any(|s| !scopes.contains(s)) => {
                        return Err("Operation requires an undeclared OAuth scope".into())
                    }
                    Kind::OAuth { .. } => {}
                    _ if !required.is_empty() => {
                        return Err("Non-OAuth scheme declares unsupported scopes".into())
                    }
                    _ => {}
                }
                choice.id = Some(id.clone());
                choice.required_scopes = required;
                Ok(kind)
            })();
            match parsed {
                Ok(kind) => choice.kind = Some(kind),
                Err(reason) => choice.reason = Some(reason),
            }
            choice
        })
        .collect()
}
pub(super) fn supported(definition: &Value, op: &Value) -> Result<(), String> {
    carriers(definition, op)?;
    if choices(definition, op).iter().any(|c| c.kind.is_some()) {
        Ok(())
    } else {
        Err(
            "No supported documented authentication alternative; inspect authentication metadata"
                .into(),
        )
    }
}
pub(super) fn has_supported(definition: &Value) -> bool {
    definition["operations"]
        .as_array()
        .is_some_and(|ops| ops.iter().any(|op| supported(definition, op).is_ok()))
}
// Carrier ownership is a property of the declaration, not execution support or
// the selected OR branch. Unsupported mTLS owns no HTTP parameters.
pub(super) fn carriers(definition: &Value, op: &Value) -> Result<Vec<(String, String)>, String> {
    let mut result = Vec::new();
    let Some(security) = effective(definition, op) else {
        return match definition["auth"]["type"].as_str() {
            Some("basic") => Ok(vec![("header".into(), "authorization".into())]),
            Some("none") => Ok(result),
            _ => Err("Unknown authentication carrier contract".into()),
        };
    };
    for alternative in security
        .as_array()
        .ok_or("Malformed authentication carrier contract")?
    {
        for id in alternative
            .as_object()
            .ok_or("Malformed authentication carrier alternative")?
            .keys()
        {
            let scheme = scheme_map(definition, op)
                .get(id)
                .filter(|v| v.is_object() && v.get("$ref").is_none())
                .ok_or("Unresolved authentication carrier contract")?;
            match scheme["type"].as_str() {
                Some("mutualTLS") => {}
                Some("http" | "basic" | "oauth2" | "openIdConnect") => {
                    result.push(("header".into(), "authorization".into()))
                }
                Some("apiKey") => {
                    let (place, name) = api_key_carrier(scheme)?;
                    let cookie = place == "cookie";
                    result.push((place, name));
                    if cookie {
                        result.push(("header".into(), "cookie".into()));
                    }
                }
                _ => return Err(
                    "Unknown authentication carrier contract; cannot classify nonsecret parameters"
                        .into(),
                ),
            }
        }
    }
    Ok(result)
}
pub(super) fn is_auth_parameter(definition: &Value, op: &Value, parameter: &Value) -> bool {
    let place = parameter["in"].as_str().unwrap_or("");
    if !["header", "query", "cookie"].contains(&place) {
        return false;
    }
    let Ok(carriers) = carriers(definition, op) else {
        return true;
    };
    carriers.iter().any(|(location, name)| {
        location == place
            && parameter["name"].as_str().is_some_and(|p| {
                if place == "header" {
                    p.eq_ignore_ascii_case(name)
                } else {
                    p == name
                }
            })
    })
}

pub(super) fn plan(definition: &Value, op: &Value, values: &Value) -> Result<Plan, String> {
    carriers(definition, op)?;
    let alternatives = choices(definition, op);
    let selected = values["auth"]["selections"].get(op["id"].as_str().unwrap_or(""));
    let choice = if let Some(selected) = selected {
        alternatives
            .iter()
            .find(|c| selected.as_u64() == Some(c.index as u64))
            .ok_or("Invalid reviewed security alternative")?
    } else {
        let mut supported = alternatives.iter().filter(|c| c.kind.is_some());
        let first = supported
            .next()
            .ok_or("No supported authentication alternative")?;
        if alternatives.len() != 1 || supported.next().is_some() {
            return Err("Explicitly select an authentication alternative for every operation; unsupported branches never imply an anonymous fallback".into());
        }
        first
    };
    let kind = choice
        .kind
        .clone()
        .ok_or("Selected authentication combination is unsupported")?;
    let oauth = if let Kind::OAuth { token_url, scopes } = &kind {
        let input = &values["auth"]["oauth"][choice.id.as_deref().unwrap()];
        if input["reviewed"] != true || input["token_url"] != *token_url {
            return Err("Explicitly review the exact documented OAuth token endpoint".into());
        }
        if !["basic", "form"].contains(&input["client_auth"].as_str().unwrap_or("")) {
            return Err("Select OAuth client authentication: basic or form".into());
        }
        let selected = scope_values(&input["scopes"])?;
        if selected.iter().any(|s| !scopes.contains(s))
            || choice.required_scopes.iter().any(|s| !selected.contains(s))
        {
            return Err("OAuth selected scopes must be documented and cover this operation".into());
        }
        json!({"token_url":token_url,"client_auth":input["client_auth"],"scopes":selected,"reviewed":true})
    } else {
        Value::Null
    };
    Ok(Plan {
        id: choice.id.clone(),
        kind,
        oauth,
    })
}
pub(super) fn configuration(
    definition: &Value,
    values: &Value,
) -> Result<(Value, BTreeMap<String, Plan>), String> {
    let mut auth = json!({"selections":{},"oauth":{}});
    let mut plans = BTreeMap::new();
    let ops = definition["operations"]
        .as_array()
        .ok_or("Invalid operation inventory")?;
    if let Some(selected) = values["auth"]["selections"].as_object() {
        if selected
            .keys()
            .any(|id| !ops.iter().any(|op| op["id"] == id.as_str()))
        {
            return Err("Unknown authentication operation selection".into());
        }
    }
    for op in ops {
        if supported(definition, op).is_err() {
            continue;
        }
        let resolved = plan(definition, op, values)?;
        let options = choices(definition, op);
        let index = values["auth"]["selections"]
            .get(op["id"].as_str().unwrap_or(""))
            .and_then(Value::as_u64)
            .unwrap_or_else(|| options.iter().find(|c| c.kind.is_some()).unwrap().index as u64);
        auth["selections"][op["id"].as_str().ok_or("Missing operation identity")?] = json!(index);
        if let Some(id) = &resolved.id {
            if !resolved.oauth.is_null() {
                if !auth["oauth"][id].is_null() && auth["oauth"][id] != resolved.oauth {
                    return Err("Conflicting OAuth configuration for one scheme".into());
                }
                auth["oauth"][id] = resolved.oauth.clone();
            }
            if let Some(previous) = plans.get(id) {
                let previous: &Plan = previous;
                if previous.kind != resolved.kind {
                    return Err("Conflicting security scheme definitions".into());
                }
            }
            plans.insert(id.clone(), resolved);
        }
    }
    Ok((auth, plans))
}
pub(super) fn context(definition: &Value, values: &Value) -> Result<String, String> {
    let (auth, _) = configuration(definition, values)?;
    let mut realms = Vec::new();
    let mut bindings = BTreeMap::new();
    for op in definition["operations"]
        .as_array()
        .ok_or("Invalid operations")?
    {
        realms.push(json!({"server":server(definition,op).map(|u|u.to_string()).unwrap_or_default(),"security":effective(definition,op),"schemes":scheme_map(definition,op)}));
        if let Ok(plan) = plan(definition, op, values) {
            if let (Some(id), Ok(server)) = (plan.id, server(definition, op)) {
                let binding = json!({"server":server.to_string(),"scheme_id":id,"scheme":scheme_map(definition,op).get(&id),"legacy":if scheme_map(definition,op).get(&id).is_none() { definition["auth"].clone() } else { Value::Null },"oauth":plan.oauth});
                bindings.insert(binding.to_string(), binding);
            }
        }
    }
    // Ordinary proved-nonsecret API inputs do not change credential recipients.
    // Their every change still increments Runtime's configuration generation.
    serde_json::to_string(
        &json!({"auth":auth,"realms":realms,"bindings":bindings.into_values().collect::<Vec<_>>(),"envelope":values["vault_envelope_id"]}),
    )
    .map_err(|_| "Invalid authentication context".into())
}

/// A new operation may reuse an existing recipient/realm, never introduce one.
/// Keep the persisted context format compatible with existing V0115 rows.
pub(super) fn compatible_context(previous: &str, current: &str) -> bool {
    if previous == current {
        return true;
    }
    let (Ok(previous), Ok(current)) = (
        serde_json::from_str::<Value>(previous),
        serde_json::from_str::<Value>(current),
    ) else {
        return false;
    };
    if previous["envelope"] != current["envelope"] {
        return false;
    }
    if let (Some(old), Some(new)) = (
        previous["bindings"].as_array(),
        current["bindings"].as_array(),
    ) {
        return new.iter().all(|binding| old.contains(binding));
    }
    let (Some(old), Some(new)) = (previous["realms"].as_array(), current["realms"].as_array())
    else {
        return false;
    };
    if new.iter().any(|realm| !old.contains(realm)) {
        return false;
    }
    let (Some(old), Some(new)) = (
        previous["auth"]["selections"].as_object(),
        current["auth"]["selections"].as_object(),
    ) else {
        return false;
    };
    if new
        .iter()
        .any(|(id, choice)| old.get(id).is_some_and(|v| v != choice))
    {
        return false;
    }
    if new.keys().any(|id| !old.contains_key(id)) {
        // Legacy contexts lack per-recipient selections. Only a single common
        // choice can safely extend them; never broadcast mixed-realm secrets.
        let Some(choice) = old.values().next() else {
            return false;
        };
        if old.values().chain(new.values()).any(|v| v != choice) {
            return false;
        }
    }
    let (Some(old), Some(new)) = (
        previous["auth"]["oauth"].as_object(),
        current["auth"]["oauth"].as_object(),
    ) else {
        return false;
    };
    new.iter().all(|(id, config)| old.get(id) == Some(config))
}

fn basic_identities(definition: &Value, values: &Value) -> Option<BTreeSet<(String, String)>> {
    let mut identities = BTreeSet::new();
    for op in definition["operations"].as_array()? {
        if route(definition, op["id"].as_str()?).is_err() {
            continue;
        }
        if let Ok(plan) = plan(definition, op, values) {
            if matches!(plan.kind, Kind::Basic) {
                identities.insert((plan.id?, origin_text(&server(definition, op).ok()?)));
            }
        }
    }
    Some(identities)
}
pub(super) fn legacy_basic_id(definition: &Value, values: &Value) -> Option<String> {
    let identities = basic_identities(definition, values)?;
    (identities.len() == 1).then(|| identities.into_iter().next().unwrap().0)
}
pub(super) fn fresh_basic_id(definition: &Value, values: &Value) -> Option<String> {
    let identities = basic_identities(definition, values)?;
    let ids = identities.iter().map(|(id, _)| id).collect::<BTreeSet<_>>();
    if ids.len() != 1 {
        return None;
    }
    let mut reviewed = BTreeSet::new();
    for id in values["reviewed_reads"].as_array()? {
        let op = operation(definition, id.as_str()?).ok()?;
        if route(definition, id.as_str()?).is_ok() {
            reviewed.insert(origin_text(&server(definition, op).ok()?));
        }
    }
    identities
        .iter()
        .all(|(_, origin)| reviewed.contains(origin))
        .then(|| ids.into_iter().next().unwrap().clone())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Secrets {
    pub schemes: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(skip)]
    legacy_basic: bool,
}
impl Drop for Secrets {
    fn drop(&mut self) {
        for fields in self.schemes.values_mut() {
            for secret in fields.values_mut() {
                secret.zeroize();
            }
        }
    }
}
impl Secrets {
    pub fn retain_compatible(&mut self, previous: &str, current: &str) {
        if compatible_context(previous, current) {
            return;
        }
        let safe = (|| {
            let old: Value = serde_json::from_str(previous).ok()?;
            let new: Value = serde_json::from_str(current).ok()?;
            if old["envelope"] != new["envelope"] {
                return None;
            }
            let (old, new) = (old["bindings"].as_array()?, new["bindings"].as_array()?);
            Some(
                new.iter()
                    .filter_map(|binding| binding["scheme_id"].as_str())
                    .filter(|id| {
                        new.iter()
                            .filter(|binding| binding["scheme_id"] == *id)
                            .all(|binding| old.contains(binding))
                    })
                    .map(str::to_owned)
                    .collect::<BTreeSet<_>>(),
            )
        })()
        .unwrap_or_default();
        self.schemes.retain(|id, fields| {
            if safe.contains(id) {
                return true;
            }
            for value in fields.values_mut() {
                value.zeroize();
            }
            false
        });
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Legacy {
            username: String,
            password: String,
        }
        if let Ok(current) = serde_json::from_slice::<Self>(bytes) {
            if !current.schemes.is_empty() || bytes == b"{\"schemes\":{}}" {
                return Ok(current);
            }
        }
        let legacy: Legacy =
            serde_json::from_slice(bytes).map_err(|_| "Invalid stored native credentials")?;
        Ok(Self {
            schemes: BTreeMap::from([(
                "basic".into(),
                BTreeMap::from([
                    ("username".into(), legacy.username),
                    ("password".into(), legacy.password),
                ]),
            )]),
            legacy_basic: true,
        })
    }
    pub fn bind_legacy(
        &mut self,
        definition: &Value,
        values: &Value,
        known_owner: bool,
    ) -> Result<(), String> {
        if !self.legacy_basic {
            return Ok(());
        }
        if !known_owner {
            return Err("Original legacy credential ownership is unknown; re-enter credentials rather than guessing a realm".into());
        }
        let id=legacy_basic_id(definition,values).ok_or("Legacy Basic credentials require explicit re-entry for ambiguous schemes or destinations")?;
        let fields = self
            .schemes
            .remove("basic")
            .ok_or("Invalid legacy Basic credentials")?;
        self.schemes.insert(id, fields);
        self.legacy_basic = false;
        Ok(())
    }
    pub fn merge(
        &mut self,
        input: Value,
        plans: &BTreeMap<String, Plan>,
        legacy_id: Option<&str>,
    ) -> Result<(), String> {
        let mut patch = if input.as_object().is_some_and(|v| v.is_empty()) {
            Secrets::default()
        } else if input.get("schemes").is_some() {
            serde_json::from_value::<Secrets>(input)
                .map_err(|_| "Invalid native scheme credential fields")?
        } else {
            Self {
                schemes: BTreeMap::from([(
                    legacy_id.ok_or("Flat Basic credentials require one unambiguous selected Basic scheme and origin")?.to_owned(),
                    serde_json::from_value(input).map_err(|_| "Invalid Basic credential fields")?,
                )]),
                legacy_basic: false,
            }
        };
        if patch.schemes.keys().any(|id| !plans.contains_key(id)) {
            return Err("Credentials reference an unselected authentication scheme".into());
        }
        self.schemes.retain(|id, fields| {
            let keep = plans.contains_key(id);
            if !keep {
                for value in fields.values_mut() {
                    value.zeroize();
                }
            }
            keep
        });
        for (id, plan) in plans {
            let fields = self.schemes.entry(id.clone()).or_default();
            if let Some(changes) = patch.schemes.get_mut(id) {
                if changes
                    .keys()
                    .any(|name| !plan.fields().contains(&name.as_str()))
                {
                    return Err("Unknown native credential field".into());
                }
                for (name, value) in std::mem::take(changes) {
                    if !value.is_empty() {
                        let target = fields.entry(name).or_default();
                        target.zeroize();
                        *target = value;
                    }
                }
            }
            for name in plan.fields() {
                let secret = fields.get(*name).filter(|v| !v.is_empty() && v.len() <= 16384 && !v.chars().any(char::is_control)).ok_or("Enter every required credential field; blank reuse is permitted only for the same destination and authentication context")?;
                if *name == "username" && secret.contains(':') {
                    return Err("HTTP Basic usernames must not contain a colon".into());
                }
                if matches!(plan.kind, Kind::Bearer)
                    && !secret.bytes().all(|b| (33..=126).contains(&b))
                {
                    return Err(
                        "Bearer token must contain visible ASCII characters without spaces".into(),
                    );
                }
            }
        }
        Ok(())
    }
    pub fn field(&self, plan: &Plan, name: &str) -> Result<&str, String> {
        self.schemes
            .get(plan.id.as_deref().unwrap_or(""))
            .and_then(|m| m.get(name))
            .map(String::as_str)
            .ok_or_else(|| "Required native credential is unavailable; configure again".into())
    }
    pub fn redact(&self, value: &mut Value, extra: &[&str], names: &[String]) {
        let mut needles = Vec::new();
        let mut identifiers = Vec::new();
        fn remember(needles: &mut Vec<Zeroizing<String>>, value: &str) {
            if value.is_empty() {
                return;
            }
            let form = Zeroizing::new(
                url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>(),
            );
            let mut rfc3986 = Zeroizing::new(String::with_capacity(value.len()));
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            for byte in value.bytes() {
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    rfc3986.push(char::from(byte));
                } else {
                    rfc3986.push('%');
                    rfc3986.push(char::from(HEX[usize::from(byte >> 4)]));
                    rfc3986.push(char::from(HEX[usize::from(byte & 15)]));
                }
            }
            needles.push(Zeroizing::new(value.to_owned()));
            // Canonical JSON previews contain escaped bytes, unlike decoded JSON results.
            if let Ok(encoded) = serde_json::to_string(value) {
                let encoded = Zeroizing::new(encoded);
                needles.push(Zeroizing::new(encoded[1..encoded.len() - 1].to_owned()));
            }
            needles.push(rfc3986);
            needles.push(Zeroizing::new(form.replace('+', "%20")));
            needles.push(form);
        }
        for fields in self.schemes.values() {
            for (name, value) in fields {
                if ["username", "client_id"].contains(&name.as_str()) {
                    remember(&mut identifiers, value);
                } else {
                    remember(&mut needles, value);
                }
            }
            let left = fields.get("username").or_else(|| fields.get("client_id"));
            let right = fields
                .get("password")
                .or_else(|| fields.get("client_secret"));
            if let (Some(left), Some(right)) = (left, right) {
                use base64::{engine::general_purpose::STANDARD, Engine};
                let joined = Zeroizing::new(format!("{left}:{right}"));
                let encoded = Zeroizing::new(STANDARD.encode(joined.as_bytes()));
                remember(&mut needles, &encoded);
            }
            if let (Some(id), Some(secret)) = (fields.get("client_id"), fields.get("client_secret"))
            {
                let encoded = oauth_basic_encoded(id, secret);
                remember(&mut needles, &encoded);
            }
        }
        for value in extra {
            remember(&mut needles, value);
        }
        needles.sort_by_key(|value| std::cmp::Reverse(value.len()));
        fn scrub(
            value: &mut Value,
            needles: &[Zeroizing<String>],
            identifiers: &[Zeroizing<String>],
            names: &[String],
        ) {
            match value {
                Value::String(text) => {
                    if identifiers.iter().any(|id| id.as_str() == text.as_str()) {
                        *text = "[REDACTED]".into();
                    }
                    for needle in needles {
                        *text = text.replace(needle.as_str(), "[REDACTED]");
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        scrub(item, needles, identifiers, names);
                    }
                }
                Value::Object(map) => {
                    for (mut name, mut item) in std::mem::take(map) {
                        let normalized: String = name
                            .chars()
                            .filter(|c| c.is_ascii_alphanumeric())
                            .flat_map(char::to_lowercase)
                            .collect();
                        if [
                            "password",
                            "token",
                            "accesstoken",
                            "refreshtoken",
                            "authorization",
                            "secret",
                            "clientsecret",
                            "clientid",
                            "apikey",
                        ]
                        .contains(&normalized.as_str())
                            || names.iter().any(|n| n.eq_ignore_ascii_case(&name))
                        {
                            item = json!("[REDACTED]");
                        } else {
                            scrub(&mut item, needles, identifiers, names);
                        }
                        if identifiers.iter().any(|id| id.as_str() == name.as_str()) {
                            name = "[REDACTED]".into();
                        }
                        for needle in needles {
                            name = name.replace(needle.as_str(), "[REDACTED]");
                        }
                        map.insert(name, item);
                    }
                }
                _ => {}
            }
        }
        scrub(value, &needles, &identifiers, names);
    }
}

fn oauth_basic_encoded(client_id: &str, secret: &str) -> Zeroizing<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let component = |value: &str| {
        Zeroizing::new(url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>())
    };
    let id = component(client_id);
    let secret = component(secret);
    let pair = Zeroizing::new(format!("{}:{}", id.as_str(), secret.as_str()));
    Zeroizing::new(STANDARD.encode(pair.as_bytes()))
}

pub(super) fn attach(
    plan: &Plan,
    secrets: &Secrets,
    url: &mut url::Url,
    headers: &mut HeaderMap,
    token: Option<&str>,
) -> Result<(), String> {
    fn header(headers: &mut HeaderMap, name: &str, value: &str) -> Result<(), String> {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| "Invalid native authentication header")?;
        if headers.contains_key(&name) {
            return Err("Authentication header collides with an ordinary setting".into());
        }
        let mut value =
            HeaderValue::from_str(value).map_err(|_| "Invalid native authentication value")?;
        value.set_sensitive(true);
        headers.insert(name, value);
        Ok(())
    }
    match &plan.kind {
        Kind::None => Ok(()),
        Kind::Basic => {
            use base64::{engine::general_purpose::STANDARD, Engine};
            let pair = Zeroizing::new(format!(
                "{}:{}",
                secrets.field(plan, "username")?,
                secrets.field(plan, "password")?
            ));
            let encoded = Zeroizing::new(format!("Basic {}", STANDARD.encode(pair.as_bytes())));
            header(headers, AUTHORIZATION.as_str(), &encoded)
        }
        Kind::Key { name, location } => {
            let key = secrets.field(plan, "api_key")?;
            if location == "header" {
                header(headers, name, key)
            } else {
                if url.query_pairs().any(|(n, _)| n == name.as_str()) {
                    return Err("Authentication query collides with an ordinary setting".into());
                }
                url.query_pairs_mut().append_pair(name, key);
                Ok(())
            }
        }
        Kind::Bearer | Kind::OAuth { .. } => {
            let value = token
                .map(Ok)
                .unwrap_or_else(|| secrets.field(plan, "token"))?;
            let encoded = Zeroizing::new(format!("Bearer {value}"));
            header(headers, AUTHORIZATION.as_str(), &encoded)
        }
    }
}
pub(super) fn protected_names(plan: &Plan) -> Vec<String> {
    match &plan.kind {
        Kind::Key { name, .. } => vec![name.clone()],
        _ => vec!["authorization".into()],
    }
}

pub(super) fn origins(definition: &Value) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    for op in definition["operations"].as_array().into_iter().flatten() {
        if let Ok(url) = server(definition, op) {
            result.insert(origin_text(&url));
        }
    }
    result
}
pub(super) fn ca_origins(definition: &Value) -> BTreeSet<String> {
    let mut result = origins(definition);
    for op in definition["operations"].as_array().into_iter().flatten() {
        for choice in choices(definition, op) {
            if let Some(Kind::OAuth { token_url, .. }) = choice.kind {
                if let Ok(url) = base_url(&token_url) {
                    result.insert(origin_text(&url));
                }
            }
        }
    }
    result
}
pub(super) fn tls_settings(
    definition: &Value,
    input: Option<&Value>,
    old: &Value,
) -> Result<Value, String> {
    let mut roots = BTreeMap::<String, String>::new();
    for item in old.as_array().into_iter().flatten() {
        if let (Some(origin), Some(pem)) = (item["origin"].as_str(), item["ca_pem"].as_str()) {
            roots.insert(origin.into(), pem.into());
        }
    }
    let allowed = ca_origins(definition);
    if let Some(input) = input {
        for item in input
            .as_array()
            .ok_or("TLS trust must be a public certificate patch array")?
        {
            let map = item.as_object().ok_or("Invalid TLS trust entry")?;
            if map
                .keys()
                .any(|k| !["origin", "ca_pem", "clear"].contains(&k.as_str()))
            {
                return Err("Only public server CA certificates are supported; no client identities or keys".into());
            }
            let raw = item["origin"]
                .as_str()
                .ok_or("Select a reviewed CA origin")?;
            let url = base_url(raw)?;
            let origin = origin_text(&url);
            if raw != origin {
                return Err("CA scope must be one exact reviewed origin without a path".into());
            }
            if item["clear"] == true {
                roots.remove(&origin);
                continue;
            }
            if !allowed.contains(&origin) {
                return Err("CA scope is not a documented API/token origin".into());
            }
            if let Some(pem) = item["ca_pem"].as_str().filter(|p| !p.is_empty()) {
                parse_ca(pem)?;
                roots.insert(origin, pem.into());
            }
        }
    }
    if roots.keys().any(|o| !allowed.contains(o)) {
        return Err("Remove CA trust for origins no longer documented by this integration".into());
    }
    Ok(json!(roots
        .into_iter()
        .map(|(origin, ca_pem)| json!({"origin":origin,"ca_pem":ca_pem}))
        .collect::<Vec<_>>()))
}
fn parse_ca(pem: &str) -> Result<Vec<reqwest::Certificate>, String> {
    if pem.len() > 256 * 1024 || pem.trim().is_empty() {
        return Err("Public CA PEM must contain at most 256 KiB".into());
    }
    let mut rest = pem.trim();
    let mut count = 0;
    while !rest.is_empty() {
        rest = rest.strip_prefix("-----BEGIN CERTIFICATE-----").ok_or(
            "CA input must contain only public CERTIFICATE PEM blocks, never private keys",
        )?;
        let end = rest
            .find("-----END CERTIFICATE-----")
            .ok_or("Incomplete public certificate PEM")?;
        rest = rest[end + "-----END CERTIFICATE-----".len()..].trim();
        count += 1;
        if count > 8 {
            return Err("Select at most eight public CA certificates".into());
        }
    }
    let certificates = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
        .map_err(|_| "Invalid public CA certificate")?;
    if certificates.is_empty() {
        return Err("No public CA certificate was supplied".into());
    }
    Ok(certificates)
}
pub(super) fn trust(
    mut builder: reqwest::ClientBuilder,
    url: &url::Url,
    values: &Value,
) -> Result<reqwest::ClientBuilder, String> {
    for item in values["tls"].as_array().into_iter().flatten() {
        if item["origin"] == origin_text(url) {
            for certificate in parse_ca(item["ca_pem"].as_str().ok_or("Invalid stored CA")?)? {
                builder = builder.add_root_certificate(certificate);
            }
        }
    }
    Ok(builder)
}

pub(super) async fn client(url: &url::Url, values: &Value) -> Result<reqwest::Client, String> {
    let port = url.port_or_known_default().ok_or("Invalid service port")?;
    let addresses: Vec<_> = match url.host().ok_or("Invalid service host")? {
        url::Host::Ipv4(ip) => vec![std::net::SocketAddr::new(IpAddr::V4(ip), port)],
        url::Host::Ipv6(ip) => vec![std::net::SocketAddr::new(IpAddr::V6(ip), port)],
        url::Host::Domain(host) => tokio::time::timeout(
            Duration::from_secs(5),
            tokio::net::lookup_host((host, port)),
        )
        .await
        .map_err(|_| "Service DNS lookup timed out")?
        .map_err(|_| "Service DNS lookup failed")?
        .collect(),
    };
    if addresses.is_empty() || addresses.iter().any(|a| forbidden_address(a.ip())) {
        return Err("Service resolved to an unauthorized address".into());
    }
    let builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(5));
    let builder = trust(builder, url, values)?;
    let builder = match url.host() {
        Some(url::Host::Domain(host)) => builder.resolve_to_addrs(host, &addresses),
        _ => builder,
    };
    builder
        .build()
        .map_err(|_| "Could not initialize verified native HTTPS transport".into())
}
pub(super) struct AccessToken {
    pub value: Zeroizing<String>,
    pub expires: Instant,
}
#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    token_type: String,
    expires_in: Value,
    scope: Option<String>,
}
impl Drop for TokenReply {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.token_type.zeroize();
        if let Some(scope) = &mut self.scope {
            scope.zeroize();
        }
    }
}
pub(super) async fn acquire_token(
    client: reqwest::Client,
    url: url::Url,
    plan: &Plan,
    secrets: &Secrets,
) -> Result<AccessToken, String> {
    let client_id = secrets.field(plan, "client_id")?;
    let secret = secrets.field(plan, "client_secret")?;
    let scopes = scope_values(&plan.oauth["scopes"])?;
    let (request, body) = {
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        form.append_pair("grant_type", "client_credentials");
        if !scopes.is_empty() {
            form.append_pair("scope", &scopes.join(" "));
        }
        let mut request = client
            .post(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            );
        if plan.oauth["client_auth"] == "basic" {
            let encoded_pair = oauth_basic_encoded(client_id, secret);
            let encoded = Zeroizing::new(format!("Basic {}", encoded_pair.as_str()));
            let mut header = HeaderValue::from_str(&encoded)
                .map_err(|_| "Invalid OAuth client authentication")?;
            header.set_sensitive(true);
            request = request.header(AUTHORIZATION, header);
        } else if plan.oauth["client_auth"] == "form" {
            form.append_pair("client_id", client_id)
                .append_pair("client_secret", secret);
        } else {
            return Err("Unsupported OAuth client authentication".into());
        }
        (request, Zeroizing::new(form.finish()))
    };
    let requested_at = Instant::now();
    let mut response = request
        .body(body.as_bytes().to_vec())
        .send()
        .await
        .map_err(|_| "OAuth token connection failed; no API request was sent")?;
    if !response.status().is_success() {
        return Err(format!(
            "OAuth token endpoint returned HTTP {}; no API request was sent",
            response.status().as_u16()
        ));
    }
    let mut bytes = Zeroizing::new(Vec::new());
    if response.content_length().is_some_and(|n| n > 65536) {
        return Err("OAuth token response exceeds 64 KiB".into());
    }
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "OAuth token response could not be read")?
    {
        if bytes.len() + chunk.len() > 65536 {
            return Err("OAuth token response exceeds 64 KiB".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let mut reply: TokenReply = serde_json::from_slice(&bytes)
        .map_err(|_| "Invalid OAuth token response; no API request was sent")?;
    if !reply.token_type.eq_ignore_ascii_case("bearer")
        || reply.access_token.is_empty()
        || !reply.access_token.bytes().all(|b| (33..=126).contains(&b))
    {
        return Err("OAuth response requires a valid Bearer access token".into());
    }
    let seconds = reply
        .expires_in
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.)
        .ok_or("OAuth response requires a finite positive expires_in")?;
    let duration =
        Duration::try_from_secs_f64(seconds).map_err(|_| "Invalid OAuth token lifetime")?;
    let expires = requested_at
        .checked_add(duration)
        .ok_or("Invalid OAuth token expiry")?;
    if let Some(granted) = &reply.scope {
        let granted = granted.split_ascii_whitespace().collect::<BTreeSet<_>>();
        let requested = scopes.iter().map(String::as_str).collect::<BTreeSet<_>>();
        if granted != requested {
            return Err("OAuth granted scopes do not match the explicitly reviewed scopes".into());
        }
    }
    Ok(AccessToken {
        value: Zeroizing::new(std::mem::take(&mut reply.access_token)),
        expires,
    })
}

pub(super) fn summary(
    definition: &Value,
    values: &Value,
    configured: bool,
    unlocked: bool,
) -> Value {
    let mut schemes = BTreeMap::<String, Value>::new();
    let mut operations = Vec::new();
    let configured_schemes = configuration(definition, values)
        .map(|(_, plans)| plans.into_keys().collect::<BTreeSet<_>>())
        .unwrap_or_default();
    for op in definition["operations"].as_array().into_iter().flatten() {
        let carrier_error = carriers(definition, op).err();
        let options = choices(definition, op);
        let supported = options
            .iter()
            .filter(|c| c.kind.is_some() && carrier_error.is_none())
            .collect::<Vec<_>>();
        let selection = values["auth"]["selections"]
            .get(op["id"].as_str().unwrap_or(""))
            .cloned()
            .unwrap_or_else(|| {
                if options.len() == 1 && supported.len() == 1 {
                    json!(supported[0].index)
                } else {
                    Value::Null
                }
            });
        let alternatives=options.into_iter().map(|choice|{
            if let Some(id)=&choice.id{
                let raw=scheme_map(definition,op).get(id).cloned().unwrap_or(json!({}));
                let (kind,field_names)=match &choice.kind{Some(k)=>(match k{Kind::None=>"none",Kind::Basic=>"basic",Kind::Key{..}=>"api_key",Kind::Bearer=>"bearer",Kind::OAuth{..}=>"oauth2"},fields(k)),None=>("unsupported",&[][..])};
                let mut item=json!({"id":id,"type":kind,"supported":choice.kind.is_some(),"reason":choice.reason,"configured":configured && configured_schemes.contains(id),"fields":field_names.iter().map(|name|json!({"name":name,"label":name.replace('_'," ")})).collect::<Vec<_>>()});
                if let Some(Kind::Key{name,location})=&choice.kind{item["name"]=json!(name);item["location"]=json!(location);}
                if let Some(Kind::OAuth{token_url,scopes})=&choice.kind{item["oauth"]=json!({"token_url":token_url,"token_urls":[token_url],"scopes":scopes,"client_auth":["basic","form"]});}
                if choice.kind.is_none(){item["name"]=raw.get("name").cloned().unwrap_or(Value::Null);}
                schemes.entry(id.clone()).or_insert(item);
            }
            let scopes=choice.id.as_ref().map(|id|json!({(id):choice.required_scopes})).unwrap_or(json!({}));
            json!({"index":choice.index,"scheme_ids":choice.scheme_ids,"scopes":scopes,"supported":choice.kind.is_some()&&carrier_error.is_none(),"reason":choice.reason.clone().or_else(||carrier_error.clone())})
        }).collect::<Vec<_>>();
        operations.push(json!({"id":op["id"],"alternatives":alternatives,"selection":selection}));
    }
    json!({"schemes":schemes.into_values().collect::<Vec<_>>(),"operations":operations,"api_origins":origins(definition),"ca_origins":ca_origins(definition),"configured":configured,"vault_unlocked":unlocked,"requires_reentry":false,"reentry_reason":null,
        "tls":values["tls"].as_array().into_iter().flatten().map(|i|json!({"origin":i["origin"],"configured":true})).collect::<Vec<_>>()})
}
