//! Native authority for reviewed custom REST reads. No credentials enter the planner.
use crate::commands::VaultState;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use zeroize::{Zeroize, Zeroizing};

pub const ID_PREFIX: &str = "custom-integration-";
pub(crate) const VAULT_OWNER_KEY: &str = "ccie_native_integration_id";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub draft: Value,
    pub active: Option<Value>,
    pub values: Value,
    pub configured: bool,
    pub tested: bool,
    pub enabled: bool,
    pub architect_enabled: bool,
    pub revision: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    record: Record,
    secret_id: Option<String>,
    generation: u64,
    #[serde(default)]
    revocation_epoch: u64,
    tested: Option<Stamp>,
    active_stamp: Option<Stamp>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    revision: u64,
    generation: u64,
    credential_version: String,
    vault_session: String,
}

/// Native-owned run lease. This is never accepted from model arguments or IPC.
#[derive(Clone)]
pub struct ReadBinding {
    id: String,
    stamp: Stamp,
    revocation_epoch: u64,
    cancelled: Arc<AtomicBool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    username: String,
    password: String,
}
impl Drop for Credentials {
    fn drop(&mut self) {
        self.username.zeroize();
        self.password.zeroize();
    }
}

pub struct Runtime {
    db: Arc<Mutex<Connection>>,
    vault: Arc<VaultState>,
}

impl Runtime {
    pub fn new(db: Arc<Mutex<Connection>>, vault: Arc<VaultState>) -> Result<Self, String> {
        Ok(Self { db, vault })
    }

    fn load(&self, id: &str) -> Result<(Stored, String), String> {
        let text: String = self
            .db
            .lock()
            .query_row(
                "SELECT state_json FROM custom_integrations WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Integration not found".to_string())?;
        let stored = serde_json::from_str(&text).map_err(|_| "Invalid integration state")?;
        Ok((stored, text))
    }

    fn write(&self, stored: &Stored, expected: Option<&str>) -> Result<(), String> {
        let text = serde_json::to_string(stored).map_err(|e| e.to_string())?;
        let db = self.db.lock();
        let changed = match expected {
            Some(old) => db.execute(
                "UPDATE custom_integrations SET state_json = ?2 WHERE id = ?1 AND state_json = ?3",
                params![stored.record.id, text, old],
            ),
            None => db.execute(
                "INSERT INTO custom_integrations (id, state_json) VALUES (?1, ?2)",
                params![stored.record.id, text],
            ),
        }
        .map_err(|e| e.to_string())?;
        if changed != 1 {
            return Err("Integration changed; reopen it and retry".into());
        }
        Ok(())
    }

    fn stamp(&self, stored: &Stored, revision: u64) -> Result<Stamp, String> {
        let envelope = stored.record.values["vault_envelope_id"]
            .as_str()
            .ok_or("Select a vault envelope")?;
        let session = self
            .vault
            .lock
            .session_id(envelope)
            .ok_or("Vault is locked; unlock it in the Vault view")?;
        let secret = stored
            .secret_id
            .as_deref()
            .ok_or("Configure Basic credentials first")?;
        let version = self
            .vault
            .store
            .secret_version(&self.db.lock(), secret)
            .map_err(|_| "Stored credentials are unavailable; configure them again")?;
        Ok(Stamp {
            revision,
            generation: stored.generation,
            credential_version: version,
            vault_session: session,
        })
    }

    fn public(&self, stored: &Stored) -> Record {
        let mut record = stored.record.clone();
        record.tested = stored.tested.as_ref().is_some_and(|stamp| {
            self.stamp(stored, record.revision)
                .is_ok_and(|current| current == *stamp)
        });
        record
    }

    pub fn save(&self, id: Option<String>, definition: Value) -> Result<Record, String> {
        validate_definition(&definition)?;
        let (mut stored, old) = match id {
            Some(id) => {
                let (stored, old) = self.load(&id)?;
                (stored, Some(old))
            }
            None => (
                Stored {
                    record: Record {
                        id: format!("{ID_PREFIX}{}", uuid::Uuid::new_v4()),
                        draft: Value::Null,
                        active: None,
                        values: json!({}),
                        configured: false,
                        tested: false,
                        enabled: false,
                        architect_enabled: false,
                        revision: 0,
                    },
                    secret_id: None,
                    generation: 0,
                    revocation_epoch: 0,
                    tested: None,
                    active_stamp: None,
                },
                None,
            ),
        };
        stored.record.draft = definition;
        stored.record.revision += 1;
        stored.tested = None;
        self.write(&stored, old.as_deref())?;
        Ok(self.public(&stored))
    }

    pub fn list(&self) -> Result<Vec<Record>, String> {
        let texts: Vec<String> = {
            let db = self.db.lock();
            let mut stmt = db
                .prepare("SELECT state_json FROM custom_integrations ORDER BY id")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
        };
        texts
            .into_iter()
            .map(|text| {
                let stored: Stored =
                    serde_json::from_str(&text).map_err(|_| "Invalid integration state")?;
                Ok(self.public(&stored))
            })
            .collect()
    }

    pub fn configure(&self, id: &str, values: Value, credentials: Value) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        if stored.record.draft["auth"]["type"] != "basic" {
            return Err("This initial integration slice supports Basic authentication only".into());
        }
        if stored.record.draft["fields"]
            .as_array()
            .is_none_or(|fields| !fields.is_empty())
        {
            return Err("Additional header/query settings are not supported yet".into());
        }
        let envelope = values["vault_envelope_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Select an unlocked vault envelope")?;
        if !self.vault.lock.is_unlocked(envelope) {
            return Err("Unlock the selected vault in the Vault view".into());
        }
        let reads = values["reviewed_reads"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("Explicitly review at least one operation as non-mutating")?;
        for read in reads {
            route(
                &stored.record.draft,
                read.as_str().ok_or("Invalid reviewed operation")?,
            )?;
        }
        if !reads
            .iter()
            .any(|id| id == &stored.record.draft["test_operation"])
        {
            return Err("The connection-test operation must be an explicitly reviewed read".into());
        }
        let unchanged = credentials.as_object().is_some_and(|c| c.is_empty())
            || (credentials["username"] == "" && credentials["password"] == "");
        let previous = stored.secret_id.clone();
        if unchanged {
            if previous.is_none() || stored.record.values["vault_envelope_id"] != envelope {
                return Err("Enter both Basic username and password".into());
            }
        } else {
            let parsed: Credentials = serde_json::from_value(credentials.clone())
                .map_err(|_| "Enter only Basic username and password")?;
            if parsed.username.is_empty()
                || parsed.password.is_empty()
                || parsed.username.contains(':')
            {
                return Err(
                    "Enter both Basic credentials; username must not contain a colon".into(),
                );
            }
            let bytes = Zeroizing::new(
                serde_json::to_vec(&credentials).map_err(|_| "Invalid credentials")?,
            );
            let secret = self
                .vault
                .store
                .add_secret(
                    &self.db.lock(),
                    &self.vault.lock,
                    envelope,
                    "password",
                    &format!("Integration {}", stored.record.id),
                    bytes,
                    std::collections::HashMap::from([(
                        VAULT_OWNER_KEY.to_string(),
                        json!(stored.record.id),
                    )]),
                )
                .map_err(|_| "Could not store credentials in the unlocked vault")?;
            stored.secret_id = Some(secret.id);
        }
        stored.record.values = json!({"vault_envelope_id": envelope, "reviewed_reads": reads});
        stored.record.configured = true;
        stored.record.enabled = false;
        stored.record.architect_enabled = false;
        stored.generation += 1;
        stored.tested = None;
        if let Err(error) = self.write(&stored, Some(&old)) {
            if !unchanged {
                let _ = self
                    .vault
                    .store
                    .delete_secret(&self.db.lock(), stored.secret_id.as_deref().unwrap());
            }
            return Err(error);
        }
        if !unchanged {
            if let Some(previous) = previous {
                let _ = self.vault.store.delete_secret(&self.db.lock(), &previous);
            }
        }
        Ok(self.public(&stored))
    }

    pub async fn test_connection(&self, id: &str) -> Result<Value, String> {
        let (stored, _) = self.load(id)?;
        let stamp = self.stamp(&stored, stored.record.revision)?;
        let operation = stored.record.draft["test_operation"]
            .as_str()
            .ok_or("Select a safe test operation")?;
        let result = self
            .fetch(&stored, &stored.record.draft, operation, &stamp, None)
            .await?;
        let (mut current, old) = self.load(id)?;
        if self.stamp(&current, current.record.revision)? != stamp {
            return Err("Configuration changed during the connection test".into());
        }
        current.tested = Some(stamp);
        self.write(&current, Some(&old))?;
        Ok(result)
    }

    pub fn activate(&self, id: &str) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        let stamp = self.stamp(&stored, stored.record.revision)?;
        if stored.tested.as_ref() != Some(&stamp) {
            return Err(
                "Run a successful connection test for this exact draft and configuration first"
                    .into(),
            );
        }
        stored.record.active = Some(stored.record.draft.clone());
        stored.revocation_epoch = stored
            .revocation_epoch
            .checked_add(1)
            .ok_or("Run revocation epoch exhausted")?;
        stored.record.enabled = true;
        stored.active_stamp = Some(stamp);
        self.write(&stored, Some(&old))?;
        Ok(self.public(&stored))
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        if enabled {
            self.check_active(&stored)?;
        }
        stored.revocation_epoch = stored
            .revocation_epoch
            .checked_add(1)
            .ok_or("Run revocation epoch exhausted")?;
        stored.record.enabled = enabled;
        stored.record.architect_enabled = false;
        self.write(&stored, Some(&old))?;
        Ok(self.public(&stored))
    }

    fn check_active(&self, stored: &Stored) -> Result<Stamp, String> {
        let active = stored
            .active_stamp
            .as_ref()
            .ok_or("Activate a tested integration first")?;
        let current = self.stamp(stored, active.revision)?;
        if current.generation != active.generation
            || current.credential_version != active.credential_version
        {
            return Err("Credentials or configuration changed; test and activate again".into());
        }
        Ok(current)
    }

    /// The normal picker and execution both resolve the same native active definitions.
    pub fn agents(&self) -> Result<Vec<crate::agents::Agent>, String> {
        Ok(self
            .list()?
            .into_iter()
            .filter(|record| record.enabled)
            .filter_map(|record| {
                let definition = record.active?;
                Some(crate::agents::Agent {
                    id: record.id,
                    name: definition["name"]
                        .as_str()
                        .unwrap_or("Custom integration")
                        .to_string(),
                    description: definition["description"].as_str().unwrap_or("").to_string(),
                    system_prompt: definition["instructions"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    model_override: None,
                    execution_mode: Some("react-code".into()),
                    engine: Some("deepagents".into()),
                    attached_skills: vec![],
                    attached_mcp_servers: vec![],
                    attached_tools: vec![],
                    allowed_commands: vec![],
                    body: String::new(),
                    path: Default::default(),
                })
            })
            .collect())
    }

    pub fn bind(&self, id: &str) -> Result<ReadBinding, String> {
        let (stored, _) = self.load(id)?;
        if !stored.record.enabled {
            return Err("Integration is inactive or disabled".into());
        }
        Ok(ReadBinding {
            id: id.to_string(),
            stamp: self.check_active(&stored)?,
            revocation_epoch: stored.revocation_epoch,
            cancelled: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn bind_with_cancel(
        &self,
        id: &str,
        cancelled: Arc<AtomicBool>,
    ) -> Result<ReadBinding, String> {
        let mut binding = self.bind(id)?;
        binding.cancelled = cancelled;
        Ok(binding)
    }

    /// Whitelisted model context, deliberately excluding origins, settings and vault references.
    pub fn descriptor(&self, binding: &ReadBinding) -> Result<Value, String> {
        let (stored, _) = self.load(&binding.id)?;
        if binding.cancelled.load(Ordering::Acquire)
            || !stored.record.enabled
            || stored.revocation_epoch != binding.revocation_epoch
            || self.check_active(&stored)? != binding.stamp
        {
            return Err("Integration run is stale or disabled".into());
        }
        let definition = stored
            .record
            .active
            .as_ref()
            .ok_or("Integration is not active")?;
        let operations = definition["operations"]
            .as_array()
            .ok_or("Invalid catalog")?
            .iter()
            .map(|operation| {
                let id = operation["id"].as_str().unwrap_or("");
                let reviewed = stored.record.values["reviewed_reads"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|value| value == id));
                json!({"id": id, "method": operation["method"], "path": operation["path"],
                "summary": operation["summary"].as_str().unwrap_or(id),
                "read_only": operation["read_only"] == true,
                "executable": reviewed && route(definition, id).is_ok()})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"id": stored.record.id, "revision": binding.stamp.revision,
            "name": definition["name"], "instructions": definition["instructions"].as_str().unwrap_or("Use the reviewed catalog."),
            "operations": operations}),
        )
    }

    pub async fn read(
        &self,
        binding: &ReadBinding,
        operation: &str,
        arguments: Value,
    ) -> Result<Value, String> {
        if arguments.as_object().is_none_or(|a| !a.is_empty()) {
            return Err("This initial slice accepts static reads without arguments only".into());
        }
        let (stored, _) = self.load(&binding.id)?;
        if binding.cancelled.load(Ordering::Acquire)
            || !stored.record.enabled
            || stored.revocation_epoch != binding.revocation_epoch
            || self.check_active(&stored)? != binding.stamp
        {
            return Err("Integration run is stale or disabled".into());
        }
        let definition = stored
            .record
            .active
            .as_ref()
            .ok_or("Integration is not active")?;
        tokio::select! {
            biased;
            _ = wait_cancelled(&binding.cancelled) => Err("Custom integration read cancelled".into()),
            result = self.fetch(&stored, definition, operation, &binding.stamp, Some(binding)) => result,
        }
    }

    async fn fetch(
        &self,
        stored: &Stored,
        definition: &Value,
        operation: &str,
        expected: &Stamp,
        binding: Option<&ReadBinding>,
    ) -> Result<Value, String> {
        let reviewed = stored.record.values["reviewed_reads"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == operation));
        if !reviewed {
            return Err("Operation has not been explicitly reviewed as non-mutating".into());
        }
        let url = route(definition, operation)?;
        let secret = stored
            .secret_id
            .as_deref()
            .ok_or("Configure credentials first")?;
        let plaintext = self
            .vault
            .store
            .read_secret(&self.db.lock(), &self.vault.lock, secret)
            .map_err(|_| "Vault is locked or credentials are unavailable")?;
        let credentials: Credentials =
            serde_json::from_slice(&plaintext).map_err(|_| "Invalid stored Basic credentials")?;
        let port = url.port_or_known_default().ok_or("Invalid port")?;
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
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(5))
            .no_proxy();
        let client = match url.host() {
            Some(url::Host::Domain(host)) => builder.resolve_to_addrs(host, &addresses),
            _ => builder,
        }
        .build()
        .map_err(|_| "Could not initialize verified HTTP transport")?;
        // Admission is revalidated after asynchronous DNS work, immediately before dispatch.
        let (latest, _) = self.load(&stored.record.id)?;
        let current = if let Some(binding) = binding {
            if !latest.record.enabled || latest.revocation_epoch != binding.revocation_epoch {
                return Err("Integration was disabled".into());
            }
            self.check_active(&latest)?
        } else {
            self.stamp(&latest, latest.record.revision)?
        };
        if current != *expected {
            return Err("Integration configuration or vault session changed".into());
        }
        if binding.is_some_and(|lease| lease.cancelled.load(Ordering::Acquire)) {
            return Err("Custom integration read cancelled before dispatch".into());
        }
        let mut response = client
            .get(url)
            .basic_auth(&credentials.username, Some(&credentials.password))
            .send()
            .await
            .map_err(|_| {
                "API connection failed; check the destination and trusted TLS certificate"
            })?;
        if !response.status().is_success() {
            return Err(format!("API returned HTTP {}", response.status().as_u16()));
        }
        const MAX_RESPONSE: usize = 1024 * 1024;
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE as u64)
        {
            return Err("API response exceeds 1 MiB".into());
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "API response could not be read")?
        {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err("API response exceeds 1 MiB".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut result: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "This initial slice requires a JSON API response")?;
        use base64::{engine::general_purpose::STANDARD, Engine};
        let encoded = Zeroizing::new(
            STANDARD.encode(format!("{}:{}", credentials.username, credentials.password)),
        );
        redact(
            &mut result,
            &credentials.username,
            &[&credentials.password, &encoded],
        );
        Ok(result)
    }
}

/// Initial pasted-JSON importer. Inventory is never filtered by the user's task.
pub fn import_openapi(text: &str) -> Result<Value, String> {
    if text.len() > 2 * 1024 * 1024 {
        return Err("Specification exceeds 2 MiB; coverage is incomplete".into());
    }
    let document: Value = serde_json::from_str(text).map_err(|_| {
        "Paste a valid OpenAPI 3 JSON document; YAML and URL imports are not supported yet"
    })?;
    if !document["openapi"]
        .as_str()
        .is_some_and(|s| s.starts_with("3."))
    {
        return Err("This initial slice supports pasted OpenAPI 3 JSON only".into());
    }
    let schemes = &document["components"]["securitySchemes"];
    let basic = document["security"]
        .as_array()
        .filter(|a| a.len() == 1)
        .and_then(|a| a[0].as_object())
        .filter(|o| o.len() == 1)
        .and_then(|o| o.keys().next())
        .is_some_and(|name| schemes[name]["type"] == "http" && schemes[name]["scheme"] == "basic");
    let mut operations = Vec::new();
    let mut warnings = Vec::new();
    let mut test_operation = None;
    let paths = document["paths"]
        .as_object()
        .ok_or("Specification needs a paths object")?;
    for (path, item) in paths {
        let item = item.as_object().ok_or("Invalid OpenAPI path item")?;
        if item.contains_key("$ref") {
            warnings.push(format!("Unresolved path reference: {path}"));
        }
        for (method, value) in item {
            if ![
                "get", "head", "post", "put", "patch", "delete", "options", "trace",
            ]
            .contains(&method.as_str())
            {
                continue;
            }
            let operation = value.as_object().ok_or("Invalid OpenAPI operation")?;
            let id = operation
                .get("operationId")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{method}_{path}"));
            let mut parameters = item
                .get("parameters")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            parameters.extend(
                operation
                    .get("parameters")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            );
            let body = operation.get("requestBody").cloned().unwrap_or(Value::Null);
            let reason = if method != "get" {
                Some("Writes/unknown methods require a later approval slice")
            } else if !parameters.is_empty() || !body.is_null() {
                Some("Operation arguments are not supported in this initial slice")
            } else if operation.contains_key("servers")
                || operation.contains_key("security")
                || item.contains_key("servers")
            {
                Some("Operation-specific server/security overrides need later catalog support")
            } else if !basic {
                Some("Only explicit global Basic authentication is supported in this slice")
            } else {
                None
            };
            let mut entry = json!({"id":id,"method":method.to_ascii_uppercase(),"path":path,
                "summary":operation.get("summary").and_then(Value::as_str).unwrap_or(""),
                "read_only":false,"parameters":parameters,"request_body":body});
            if let Some(reason) = reason {
                entry["unsupported_reason"] = json!(reason);
            } else if test_operation.is_none() {
                test_operation = Some(id);
            }
            for key in ["servers", "security"] {
                if let Some(value) = operation.get(key).or_else(|| item.get(key)) {
                    entry[key] = value.clone();
                }
            }
            operations.push(entry);
        }
    }
    let servers = document["servers"]
        .as_array()
        .ok_or("Specify one explicit HTTPS API server")?
        .iter()
        .map(|s| s["url"].clone())
        .collect::<Vec<_>>();
    let definition = json!({"name":document["info"]["title"],
        "description":document["info"]["description"].as_str().unwrap_or(""),
        "instructions":"Use only the structured catalog and reviewed native reads. Unsupported operations cannot execute.",
        "servers":servers,"auth":{"type":if basic { "basic" } else { "unsupported" }},
        "fields":[],"operations":operations,"test_operation":test_operation,
        "sources":["Pasted OpenAPI JSON"],"warnings":warnings});
    validate_definition(&definition)?;
    Ok(definition)
}

fn validate_definition(value: &Value) -> Result<(), String> {
    if serde_json::to_vec(value)
        .map_err(|_| "Invalid definition")?
        .len()
        > 2 * 1024 * 1024
    {
        return Err("Definition exceeds 2 MiB; import coverage is incomplete".into());
    }
    if value["name"]
        .as_str()
        .is_none_or(|s| s.trim().is_empty() || s.len() > 120)
    {
        return Err("Integration needs a name of at most 120 characters".into());
    }
    let servers = value["servers"]
        .as_array()
        .filter(|a| a.len() == 1)
        .ok_or("This initial slice requires one explicit API server")?;
    base_url(servers[0].as_str().ok_or("Invalid API server")?)?;
    let auth = value["auth"]
        .as_object()
        .ok_or("Missing authentication declaration")?;
    if auth.keys().any(|k| {
        ![
            "type",
            "name",
            "location",
            "token_url",
            "scopes",
            "client_auth",
        ]
        .contains(&k.as_str())
    }) {
        return Err("Credential values must not be included in a definition".into());
    }
    let operations = value["operations"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("Definition needs documented operations")?;
    let mut ids = HashSet::new();
    for operation in operations {
        let id = operation["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 160)
            .ok_or("Operation needs a stable identifier")?;
        if !ids.insert(id) {
            return Err("Duplicate operation identifiers must be resolved".into());
        }
        if !operation["method"].is_string() || !operation["path"].is_string() {
            return Err("Every operation needs a method and path".into());
        }
    }
    Ok(())
}

fn base_url(text: &str) -> Result<url::Url, String> {
    let url = url::Url::parse(text).map_err(|_| "Invalid API server URL")?;
    let secure = url.scheme() == "https";
    #[cfg(test)]
    let secure = secure
        || (url.scheme() == "http"
            && match url.host() {
                Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                Some(url::Host::Domain(name)) => name == "localhost",
                None => false,
            });
    if !secure
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("API server must be credential-free HTTPS without a query or fragment".into());
    }
    Ok(url)
}

fn route(definition: &Value, id: &str) -> Result<url::Url, String> {
    if definition["auth"]["type"] != "basic" {
        return Err("Only Basic authentication is supported in this slice".into());
    }
    let operation = definition["operations"]
        .as_array()
        .and_then(|a| a.iter().find(|op| op["id"] == id))
        .ok_or("Unknown API operation")?;
    if operation["method"] != "GET" || operation["read_only"] != true {
        return Err(
            "Only explicitly reviewed non-mutating GET operations are executable in this slice"
                .into(),
        );
    }
    if operation["parameters"]
        .as_array()
        .is_some_and(|a| !a.is_empty())
        || !operation["request_body"].is_null()
        || operation.get("servers").is_some()
        || operation.get("security").is_some()
    {
        return Err("Operation inputs or overrides require later catalog support".into());
    }
    let path = operation["path"].as_str().ok_or("Invalid operation path")?;
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.contains("//")
        || path
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "%?#{}\\".contains(c))
        || path.split('/').any(|p| p == "." || p == "..")
    {
        return Err("Only unambiguous static API paths are supported in this slice".into());
    }
    let base = base_url(definition["servers"][0].as_str().ok_or("Missing server")?)?;
    let target = base_url(&format!("{}{}", base.as_str().trim_end_matches('/'), path))?;
    if target.origin() != base.origin() {
        return Err("Operation changes the approved API origin".into());
    }
    Ok(target)
}

async fn wait_cancelled(flag: &AtomicBool) {
    // The shared chat-cancellation contract is atomic; no additional per-run channel.
    while !flag.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn forbidden_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            ip.is_unspecified() || ip.is_multicast() || ip.is_link_local() || ip.is_broadcast()
        }
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(|ip| forbidden_address(IpAddr::V4(ip)))
            .unwrap_or(ip.is_unspecified() || ip.is_multicast() || ip.is_unicast_link_local()),
    }
}

fn redact(value: &mut Value, username: &str, needles: &[&str]) {
    match value {
        Value::String(text) => redact_text(text, username, needles),
        Value::Array(values) => values.iter_mut().for_each(|v| redact(v, username, needles)),
        Value::Object(values) => {
            for (mut key, mut value) in std::mem::take(values) {
                if [
                    "password",
                    "token",
                    "access_token",
                    "authorization",
                    "secret",
                ]
                .contains(&key.to_ascii_lowercase().as_str())
                {
                    value = json!("[REDACTED]");
                } else {
                    redact(&mut value, username, needles);
                }
                redact_text(&mut key, username, needles);
                values.insert(key, value);
            }
        }
        _ => {}
    }
}

fn redact_text(text: &mut String, username: &str, needles: &[&str]) {
    if text == username {
        *text = "[REDACTED]".into();
    }
    for secret in needles.iter().filter(|s| !s.is_empty()) {
        *text = text.replace(secret, "[REDACTED]");
    }
}

#[cfg(test)]
#[path = "custom_integrations_tests.rs"]
mod tests;
