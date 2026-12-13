//! Native authority for reviewed custom REST reads. No credentials enter the planner.
use crate::commands::{ApprovalDecision, VaultState};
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
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::{Zeroize, Zeroizing};

#[path = "custom_integrations_auth.rs"]
mod auth;
#[path = "custom_integrations_builder.rs"]
pub mod builder;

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
    #[serde(default)]
    pub authentication: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder: Option<Value>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    record: Record,
    secret_id: Option<String>,
    generation: u64,
    #[serde(default)]
    revocation_epoch: u64,
    #[serde(default)]
    architect_epoch: u64,
    tested: Option<Stamp>,
    active_stamp: Option<Stamp>,
    #[serde(default)]
    credential_context: Option<String>,
    #[serde(default)]
    no_auth: bool,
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
    architect_epoch: Option<u64>,
    pub(crate) process_guard: Option<crate::bridge::ProcessGuard>,
    cancelled: Arc<AtomicBool>,
}

pub(crate) const CHANGE_APPROVAL_PREFIX: &str = "custom-change-";

#[derive(Clone, Debug, Serialize)]
pub struct ApprovalPreview {
    pub request_id: String,
    pub integration_id: String,
    pub operation_id: String,
    pub name: String,
    pub method: String,
    pub url: String,
    pub query: Value,
    pub headers: Value,
    pub body: Value,
    pub has_body: bool,
    pub summary: String,
    pub expires_at_ms: u64,
}

// Not deserializable or cloneable: the native snapshot is consumed by one dispatch.
struct NativeRequest {
    method: reqwest::Method,
    url: url::Url,
    body: Option<Zeroizing<Vec<u8>>>,
    headers: reqwest::header::HeaderMap,
    auth: auth::Plan,
    approved_change: bool,
    expires: Option<Instant>,
}

#[derive(Clone)]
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
        self.write_prepared(&db, stored, &text, expected)
    }

    /// Shared CAS admission while a caller already owns the database commit lock.
    fn write_prepared(
        &self,
        db: &Connection,
        stored: &Stored,
        text: &str,
        expected: Option<&str>,
    ) -> Result<(), String> {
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
        if stored.no_auth && stored.record.configured {
            return Ok(Stamp {
                revision,
                generation: stored.generation,
                credential_version: "no-auth".into(),
                vault_session: "no-auth".into(),
            });
        }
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
            .ok_or("Configure native credentials first")?;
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
        let unlocked = stored.no_auth
            || stored.record.values["vault_envelope_id"]
                .as_str()
                .is_some_and(|id| self.vault.lock.is_unlocked(id));
        record.authentication =
            auth::summary(&record.draft, &record.values, record.configured, unlocked);
        if stored.secret_id.is_some() {
            let previous = stored.credential_context.clone().or_else(|| {
                record
                    .active
                    .as_ref()
                    .and_then(|d| auth::context(d, &record.values).ok())
            });
            let changed = auth::context(&record.draft, &record.values)
                .map_or(true, |current| previous.as_ref() != Some(&current));
            record.authentication["requires_reentry"] = json!(changed);
            if changed {
                record.authentication["reentry_reason"] = json!("Destination/authentication settings changed; re-enter every credential field before reuse.");
            }
        }
        record
    }

    fn empty() -> Stored {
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
                authentication: Value::Null,
                builder: None,
            },
            secret_id: None,
            generation: 0,
            revocation_epoch: 0,
            architect_epoch: 0,
            tested: None,
            active_stamp: None,
            credential_context: None,
            no_auth: false,
        }
    }

    pub fn save(&self, id: Option<String>, mut definition: Value) -> Result<Record, String> {
        validate_definition(&definition)?;
        let (mut stored, old) = match id {
            Some(id) => {
                let (stored, old) = self.load(&id)?;
                (stored, Some(old))
            }
            None => (Self::empty(), None),
        };
        if stored.record.builder.is_some()
            || definition["operations"].as_array().is_some_and(|ops| {
                ops.iter()
                    .any(|op| op.get("connection_test_without_arguments").is_some())
            })
        {
            builder::refresh(&mut definition)?;
        }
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

    pub fn configure(
        &self,
        id: &str,
        mut values: Value,
        credentials: Value,
    ) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        let settings = builder::settings(&stored.record.draft, &values)?;
        if values.get("auth").is_none() {
            values["auth"] = stored
                .record
                .values
                .get("auth")
                .cloned()
                .unwrap_or(json!({}));
        }
        let (authentication, plans) = auth::configuration(&stored.record.draft, &values)?;
        let no_auth = plans.is_empty();
        let envelope = values["vault_envelope_id"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        if !no_auth && !self.vault.lock.is_unlocked(&envelope) {
            return Err("Select and unlock a vault envelope in the Vault view".into());
        }
        let reads = values["reviewed_reads"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("Explicitly review at least one operation as non-mutating")?
            .clone();
        for read in &reads {
            let id = read.as_str().ok_or("Invalid reviewed operation")?;
            let candidate = operation(&stored.record.draft, id)?;
            if candidate["read_only"] != true
                || !["GET", "POST"].contains(&candidate["method"].as_str().unwrap_or(""))
            {
                return Err("Only explicitly reviewed GET/POST operations may be automatic reads; other methods always require approval".into());
            }
            route(&stored.record.draft, id)?;
            auth::plan(&stored.record.draft, candidate, &values)?;
        }
        if !reads
            .iter()
            .any(|id| id == &stored.record.draft["test_operation"])
        {
            return Err("The connection-test operation must be an explicitly reviewed read".into());
        }
        let tls = auth::tls_settings(
            &stored.record.draft,
            values.get("tls"),
            &stored.record.values["tls"],
        )?;
        let canonical = json!({"vault_envelope_id":envelope,"reviewed_reads":reads,"settings":settings,"auth":authentication,"tls":tls});
        let context = auth::context(&stored.record.draft, &canonical)?;
        let previous_context = stored.credential_context.clone().or_else(|| {
            stored
                .record
                .active
                .as_ref()
                .and_then(|d| auth::context(d, &stored.record.values).ok())
        });
        let previous = stored.secret_id.clone();
        let mut secrets = if stored.record.configured && previous_context.as_ref() == Some(&context)
        {
            // Missing/corrupt ciphertext can be replaced with a complete fresh
            // payload; the required-field merge still rejects blank reuse.
            self.read_credentials(&stored).unwrap_or_default()
        } else {
            auth::Secrets::default()
        };
        let complete_flat = credentials.get("schemes").is_none()
            && ["username", "password"].iter().all(|name| {
                credentials[*name]
                    .as_str()
                    .is_some_and(|value| !value.is_empty())
            });
        let legacy_id = auth::legacy_basic_id(&stored.record.draft, &canonical).or_else(|| {
            complete_flat
                .then(|| auth::fresh_basic_id(&stored.record.draft, &canonical))
                .flatten()
        });
        secrets.merge(credentials, &plans, legacy_id.as_deref())?;
        stored.secret_id = if no_auth {
            None
        } else {
            let bytes = Zeroizing::new(
                serde_json::to_vec(&secrets).map_err(|_| "Invalid native credential payload")?,
            );
            let added = self
                .vault
                .store
                .add_secret(
                    &self.db.lock(),
                    &self.vault.lock,
                    &envelope,
                    "password",
                    &format!("Integration {}", stored.record.id),
                    bytes,
                    std::collections::HashMap::from([(
                        VAULT_OWNER_KEY.to_owned(),
                        json!(stored.record.id),
                    )]),
                )
                .map_err(|_| "Could not store credentials in the unlocked vault")?;
            Some(added.id)
        };
        stored.no_auth = no_auth;
        stored.credential_context = Some(context);
        stored.record.values = canonical;
        stored.record.configured = true;
        stored.record.enabled = false;
        stored.record.architect_enabled = false;
        stored.generation = stored
            .generation
            .checked_add(1)
            .ok_or("Configuration generation exhausted")?;
        stored.tested = None;
        if let Err(error) = self.write(&stored, Some(&old)) {
            if let Some(id) = &stored.secret_id {
                let _ = self.vault.store.delete_secret(&self.db.lock(), id);
            }
            return Err(error);
        }
        if let Some(id) = previous {
            let _ = self.vault.store.delete_secret(&self.db.lock(), &id);
        }
        Ok(self.public(&stored))
    }

    pub fn clear_credentials(&self, id: &str) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        let previous = stored.secret_id.take();
        stored.no_auth = false;
        stored.credential_context = None;
        stored.record.configured = false;
        stored.record.enabled = false;
        stored.record.architect_enabled = false;
        stored.tested = None;
        stored.active_stamp = None;
        stored.generation = stored
            .generation
            .checked_add(1)
            .ok_or("Configuration generation exhausted")?;
        stored.revocation_epoch = stored
            .revocation_epoch
            .checked_add(1)
            .ok_or("Run revocation epoch exhausted")?;
        stored.architect_epoch = stored
            .architect_epoch
            .checked_add(1)
            .ok_or("Architect revocation epoch exhausted")?;
        // Revoke persisted authority before best-effort deletion of ciphertext.
        self.write(&stored, Some(&old))?;
        if let Some(id) = previous {
            let _ = self.vault.store.delete_secret(&self.db.lock(), &id);
        }
        Ok(self.public(&stored))
    }

    fn read_credentials(&self, stored: &Stored) -> Result<auth::Secrets, String> {
        if stored.no_auth {
            return Ok(auth::Secrets::default());
        }
        let id = stored
            .secret_id
            .as_deref()
            .ok_or("Configure native credentials first")?;
        let bytes = self
            .vault
            .store
            .read_secret(&self.db.lock(), &self.vault.lock, id)
            .map_err(|_| "Vault is locked or native credentials are unavailable")?;
        let mut secrets = auth::Secrets::decode(&bytes)?;
        secrets.bind_legacy(
            stored
                .record
                .active
                .as_ref()
                .unwrap_or(&stored.record.draft),
            &stored.record.values,
        )?;
        Ok(secrets)
    }

    pub async fn test_connection(&self, id: &str) -> Result<Value, String> {
        let (stored, _) = self.load(id)?;
        if !stored.record.configured {
            return Err("Configure the integration before testing".into());
        }
        let previous = stored.credential_context.clone().or_else(|| {
            stored
                .record
                .active
                .as_ref()
                .and_then(|definition| auth::context(definition, &stored.record.values).ok())
        });
        let current = auth::context(&stored.record.draft, &stored.record.values)?;
        if previous.as_ref() != Some(&current) {
            return Err("Draft destination or authentication context changed; re-enter credentials and configure before testing".into());
        }
        let stamp = self.stamp(&stored, stored.record.revision)?;
        let operation = stored.record.draft["test_operation"]
            .as_str()
            .ok_or("Select a safe test operation")?;
        if !reviewed_read(&stored, &stored.record.draft, operation) {
            return Err(
                "Connection tests require an explicitly reviewed non-mutating operation".into(),
            );
        }
        let request = prepare_request(
            &stored.record.draft,
            operation,
            json!({}),
            &stored.record.values,
        )?;
        let result = self.fetch(&stored, request, &stamp, None).await?;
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
        if stored.record.draft["coverage"]["complete"] == false {
            return Err("Import coverage is incomplete; resolve source/reference diagnostics before activation".into());
        }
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

    pub fn set_availability(
        &self,
        id: &str,
        enabled: bool,
        architect_enabled: Option<bool>,
    ) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        if architect_enabled == Some(true) && !enabled {
            return Err("Activate and enable the integration before Architect opt-in".into());
        }
        let architect = enabled && architect_enabled.unwrap_or(stored.record.architect_enabled);
        if (enabled && !stored.record.enabled) || (architect && !stored.record.architect_enabled) {
            self.check_active(&stored)?;
        }
        if stored.record.enabled != enabled {
            stored.revocation_epoch = stored
                .revocation_epoch
                .checked_add(1)
                .ok_or("Run revocation epoch exhausted")?;
        }
        if stored.record.architect_enabled != architect {
            stored.architect_epoch = stored
                .architect_epoch
                .checked_add(1)
                .ok_or("Architect revocation epoch exhausted")?;
        }
        stored.record.enabled = enabled;
        stored.record.architect_enabled = architect;
        self.write(&stored, Some(&old))?;
        Ok(self.public(&stored))
    }

    pub fn bind_architect(
        &self,
        id: &str,
        cancelled: Arc<AtomicBool>,
    ) -> Result<ReadBinding, String> {
        let (stored, _) = self.load(id)?;
        if !stored.record.enabled || !stored.record.architect_enabled {
            return Err("Integration is not enabled and opted into Network Architect".into());
        }
        Ok(ReadBinding {
            id: id.to_owned(),
            stamp: self.check_active(&stored)?,
            revocation_epoch: stored.revocation_epoch,
            architect_epoch: Some(stored.architect_epoch),
            process_guard: None,
            cancelled,
        })
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<Record, String> {
        self.set_availability(id, enabled, None)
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

    fn check_binding(&self, stored: &Stored, binding: &ReadBinding) -> Result<Stamp, String> {
        if binding.cancelled.load(Ordering::Acquire)
            || !stored.record.enabled
            || stored.revocation_epoch != binding.revocation_epoch
            || binding.architect_epoch.is_some_and(|epoch| {
                !stored.record.architect_enabled || stored.architect_epoch != epoch
            })
            || binding.process_guard.as_ref().is_some_and(|alive| !alive())
        {
            return Err("Integration run is stale or disabled".into());
        }
        let current = self.check_active(stored)?;
        if current != binding.stamp {
            return Err("Integration configuration or vault session changed".into());
        }
        Ok(current)
    }

    pub(crate) fn validate_binding(&self, binding: &ReadBinding) -> Result<(), String> {
        let (stored, _) = self.load(&binding.id)?;
        self.check_binding(&stored, binding).map(|_| ())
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

    /// Only installed, executable native destinations constrain mixed built-in transport.
    /// Draft candidates and unsupported templates must not poison unrelated active runs.
    pub fn protected_origins(&self) -> Result<HashSet<String>, String> {
        let mut origins = HashSet::new();
        for record in self.list()? {
            if let Some(active) = record.active {
                if let Some(operations) = active["operations"].as_array() {
                    for operation in operations {
                        if let Some(id) = operation["id"].as_str() {
                            if let Ok(url) = route(&active, id) {
                                origins.insert(url.origin().ascii_serialization());
                                if let Ok(plan) = auth::plan(&active, operation, &record.values) {
                                    if matches!(plan.kind, auth::Kind::OAuth { .. }) {
                                        if let Some(token) = plan.oauth["token_url"]
                                            .as_str()
                                            .and_then(|url| base_url(url).ok())
                                        {
                                            origins.insert(token.origin().ascii_serialization());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(origins)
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
            architect_epoch: None,
            process_guard: None,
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
        self.check_binding(&stored, binding)?;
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
                let reviewed = reviewed_read(&stored, definition, id);
                json!({"id": id, "method": operation["method"], "path": operation["path"],
                "summary": operation["summary"].as_str().unwrap_or(id),
                "read_only": reviewed && operation["read_only"] == true,
                "executable": reviewed && operation["read_only"] == true && route(definition, id).is_ok() && auth::plan(definition,operation,&stored.record.values).is_ok(),
                "can_change": !(reviewed && operation["read_only"] == true) && route(definition, id).is_ok() && auth::plan(definition,operation,&stored.record.values).is_ok(),
                "parameters": operation["parameters"].as_array().into_iter().flatten()
                    .filter(|parameter| !auth::is_auth_parameter(definition,operation,parameter)).cloned().collect::<Vec<_>>(),
                "request_body": operation["request_body"]})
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
        let (stored, _) = self.load(&binding.id)?;
        self.check_binding(&stored, binding)?;
        let definition = stored
            .record
            .active
            .as_ref()
            .ok_or("Integration is not active")?;
        if !reviewed_read(&stored, definition, operation) {
            return Err("Operation requires a fresh native user approval".into());
        }
        let request = prepare_request(definition, operation, arguments, &stored.record.values)?;
        tokio::select! {
            biased;
            _ = wait_cancelled(&binding.cancelled) => Err("Custom integration read cancelled".into()),
            result = self.fetch(&stored, request, &binding.stamp, Some(binding)) => result,
        }
    }

    pub async fn request_change<F, Fut>(
        &self,
        binding: &ReadBinding,
        operation_id: &str,
        arguments: Value,
        ttl: Duration,
        ask: F,
    ) -> Result<Value, String>
    where
        F: FnOnce(ApprovalPreview) -> Fut,
        Fut: std::future::Future<Output = Result<ApprovalDecision, String>>,
    {
        if ttl.is_zero() || ttl > Duration::from_secs(300) {
            return Err("Invalid approval lifetime".into());
        }
        self.descriptor(binding)?;
        let (stored, _) = self.load(&binding.id)?;
        let definition = stored
            .record
            .active
            .as_ref()
            .ok_or("Integration is not active")?;
        let mut request =
            prepare_request(definition, operation_id, arguments, &stored.record.values)?;
        let deadline = Instant::now() + ttl;
        let mut public_body = match &request.body {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|_| "Invalid canonical body")?,
            None => Value::Null,
        };
        // Decryption is confined to preview sanitization; no credentials or
        // OAuth tokens survive the approval wait or enter the public snapshot.
        let mut public_url = json!(request.url.to_string());
        let mut public_query = json!(request
            .url
            .query_pairs()
            .into_owned()
            .collect::<std::collections::BTreeMap<_, _>>());
        let mut public_headers = json!({});
        for (name, value) in &request.headers {
            public_headers[name.as_str()] =
                json!(value.to_str().map_err(|_| "Invalid fixed header preview")?);
        }
        if request.body.is_some() {
            public_headers["Content-Type"] = json!("application/json");
        }
        {
            let secrets = self.read_credentials(&stored)?;
            let names = auth::protected_names(&request.auth);
            for value in [
                &mut public_body,
                &mut public_url,
                &mut public_query,
                &mut public_headers,
            ] {
                secrets.redact(value, &[], &names);
            }
        }
        let preview = ApprovalPreview {
            request_id: format!("{CHANGE_APPROVAL_PREFIX}{}", uuid::Uuid::new_v4()),
            integration_id: binding.id.clone(),
            operation_id: operation_id.to_owned(),
            name: definition["name"]
                .as_str()
                .unwrap_or("Custom integration")
                .to_owned(),
            method: request.method.to_string(),
            url: public_url
                .as_str()
                .ok_or("Invalid public request URL")?
                .to_owned(),
            query: public_query,
            headers: public_headers,
            body: public_body,
            has_body: request.body.is_some(),
            summary: operation(definition, operation_id)?["summary"]
                .as_str()
                .unwrap_or(operation_id)
                .to_owned(),
            expires_at_ms: SystemTime::now()
                .checked_add(ttl)
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
                .unwrap_or(0),
        };
        if serde_json::to_vec(&preview)
            .map_err(|_| "Invalid preview")?
            .len()
            > 512 * 1024
        {
            return Err("Approval preview exceeds 512 KiB; submit a smaller proposal".into());
        }
        let revoked = async {
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let current = self
                    .load(&binding.id)
                    .and_then(|(stored, _)| self.check_binding(&stored, binding));
                if let Err(error) = current {
                    break error;
                }
            }
        };
        let decision = tokio::select! {
            biased;
            _ = wait_cancelled(&binding.cancelled) => return Err("Change cancelled; no request was sent".into()),
            error = revoked => return Err(format!("{error}; approval revoked and no request was sent")),
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => return Err("Approval expired; no request was sent".into()),
            decision = ask(preview) => decision?,
        };
        if Instant::now() >= deadline {
            return Err("Approval expired; no request was sent".into());
        }
        match decision {
            ApprovalDecision::Reject => {
                return Err("Change denied by the user; no request was sent".into())
            }
            ApprovalDecision::Run(Value::Null) => {}
            ApprovalDecision::Run(_) => {
                return Err(
                    "Edited requests require a new proposal and fresh review; no request was sent"
                        .into(),
                )
            }
        }
        self.descriptor(binding)?;
        request.approved_change = true;
        request.expires = Some(deadline);
        tokio::select! {
            biased;
            _ = wait_cancelled(&binding.cancelled) => Err("Change cancelled; a dispatched request cannot be recalled".into()),
            result = self.fetch(&stored, request, &binding.stamp, Some(binding)) => result,
        }
    }

    async fn fetch(
        &self,
        stored: &Stored,
        request: NativeRequest,
        expected: &Stamp,
        binding: Option<&ReadBinding>,
    ) -> Result<Value, String> {
        let NativeRequest {
            method,
            mut url,
            body,
            mut headers,
            auth,
            approved_change,
            expires,
        } = request;
        let credentials = self.read_credentials(stored)?;
        self.admit(stored, expected, binding, expires)?;
        let token = if matches!(auth.kind, auth::Kind::OAuth { .. }) {
            let token_url = base_url(
                auth.oauth["token_url"]
                    .as_str()
                    .ok_or("Missing reviewed token endpoint")?,
            )?;
            let token_client = auth::client(&token_url, &stored.record.values).await?;
            self.admit(stored, expected, binding, expires)?;
            let issued = auth::acquire_token(token_client, token_url, &auth, &credentials).await?;
            self.admit(stored, expected, binding, expires)?;
            Some(issued)
        } else {
            None
        };
        let client = auth::client(&url, &stored.record.values).await?;
        // Token I/O and DNS never extend authority: revalidate immediately
        // before the only API dispatch, including expiry and approval deadline.
        self.admit(stored, expected, binding, expires)?;
        if token.as_ref().is_some_and(|t| Instant::now() >= t.expires) {
            return Err(
                "OAuth token expired before API dispatch; acquire again through a new request"
                    .into(),
            );
        }
        auth::attach(
            &auth,
            &credentials,
            &mut url,
            &mut headers,
            token.as_ref().map(|t| t.value.as_str()),
        )?;
        let mut builder = client.request(method, url).headers(headers);
        if let Some(body) = body {
            builder = builder
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_vec());
        }
        let dispatched_error = |message: &str| -> String {
            if approved_change {
                format!("{message}. Change outcome is uncertain after dispatch. No automatic retry was made; inspect remote state before a new proposal.")
            } else {
                message.to_owned()
            }
        };
        let mut response = builder.send().await.map_err(|_| {
            dispatched_error(
                "API connection failed; check the destination and trusted TLS certificate",
            )
        })?;
        if !response.status().is_success() {
            return Err(dispatched_error(&format!(
                "API returned HTTP {}",
                response.status().as_u16()
            )));
        }
        const MAX_RESPONSE: usize = 1024 * 1024;
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE as u64)
        {
            return Err(dispatched_error("API response exceeds 1 MiB"));
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| dispatched_error("API response could not be read"))?
        {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err(dispatched_error("API response exceeds 1 MiB"));
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut result: Value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .map_err(|_| dispatched_error("This initial slice requires a JSON API response"))?
        };
        let extra = token
            .as_ref()
            .map(|t| vec![t.value.as_str()])
            .unwrap_or_default();
        credentials.redact(&mut result, &extra, &auth::protected_names(&auth));
        Ok(result)
    }

    fn admit(
        &self,
        stored: &Stored,
        expected: &Stamp,
        binding: Option<&ReadBinding>,
        expires: Option<Instant>,
    ) -> Result<(), String> {
        let (latest, _) = self.load(&stored.record.id)?;
        let current = if let Some(binding) = binding {
            self.check_binding(&latest, binding)?
        } else {
            self.stamp(&latest, latest.record.revision)?
        };
        if current != *expected {
            return Err("Integration configuration or vault session changed".into());
        }
        if binding.is_some_and(|lease| lease.cancelled.load(Ordering::Acquire)) {
            return Err("Custom integration request cancelled before dispatch".into());
        }
        if expires.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err("Approval expired before dispatch; no request was sent".into());
        }
        Ok(())
    }
}

#[path = "custom_integrations_import.rs"]
mod importer;

/// Compatibility entrypoint; inventory is never filtered by a task or model.
pub fn import_openapi(text: &str) -> Result<Value, String> {
    importer::import(text, "Pasted OpenAPI JSON/YAML")
}

pub fn import_openapi_documents(documents: &[Value]) -> Result<Value, String> {
    importer::import_documents(documents)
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
        .ok_or("Invalid API server inventory")?;
    if value.get("coverage").is_none() {
        if servers.len() != 1 {
            return Err("This initial slice requires one explicit API server".into());
        }
        base_url(servers[0].as_str().ok_or("Invalid API server")?)?;
    } else if servers.iter().any(|s| !s.is_string()) {
        return Err("API server inventory must contain strings".into());
    }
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
        .filter(|a| !a.is_empty() || value["coverage"]["complete"] == false)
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
    if text
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || "{}\\".contains(c))
    {
        return Err("API server templates and ambiguous URL characters are unsupported".into());
    }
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
    let operation = definition["operations"]
        .as_array()
        .and_then(|a| a.iter().find(|op| op["id"] == id))
        .ok_or("Unknown API operation")?;
    if operation["operation_kind"] == "inbound" {
        return Err(
            "Callback/webhook inbound operations are inventoried, not executable outbound requests"
                .into(),
        );
    }
    if importer::has_operation_reference(&operation["documented_contract"])
        || operation["effective_servers"]
            .as_array()
            .is_some_and(|servers| servers.iter().any(|server| server.get("$ref").is_some()))
        || operation["diagnostics"].as_array().is_some_and(|items| {
            items.iter().any(|d| {
                !d.as_str()
                    .is_some_and(|d| d.starts_with("Duplicate or invalid documented operationId"))
            })
        })
    {
        return Err(
            "Unresolved or unsupported documented contract; inspect operation diagnostics".into(),
        );
    }
    if !["GET", "POST", "PUT", "PATCH", "DELETE"]
        .contains(&operation["method"].as_str().unwrap_or(""))
    {
        return Err("Unsupported HTTP method".into());
    }
    if !operation["parameters"].is_null() {
        builder::operation_fields(definition, operation)?;
    }
    if let Some(servers) = operation.get("effective_servers") {
        let contract = &operation["documented_contract"];
        if contract
            .get("servers")
            .is_some_and(|declared| declared != servers)
            || contract
                .get("security")
                .is_some_and(|declared| declared != &operation["effective_security"])
            || contract
                .get("requestBody")
                .is_some_and(|declared| declared != &operation["request_body"])
            || contract.get("parameters").is_some_and(|declared| {
                declared.as_array().is_none_or(|parameters| {
                    parameters.iter().any(|p| {
                        operation["parameters"]
                            .as_array()
                            .is_none_or(|all| !all.contains(p))
                    })
                })
            })
        {
            return Err("Unsupported or inconsistent documented operation contract".into());
        }
    } else if operation.get("servers").is_some() || operation.get("security").is_some() {
        return Err("Operation overrides require a resolved structured contract".into());
    }
    auth::supported(definition, operation)?;
    let body = &operation["request_body"];
    if !body.is_null() {
        let content = body["content"]
            .as_object()
            .filter(|content| content.len() == 1)
            .ok_or("Only one application/json request media type is supported in this slice")?;
        if !content
            .get("application/json")
            .is_some_and(Value::is_object)
            || importer::has_body_reference(body)
            || body["content"]["application/json"]
                .get("encoding")
                .is_some()
        {
            return Err("Only inline application/json request bodies without custom encoding are supported in this slice".into());
        }
        supported_json_schema(&body["content"]["application/json"]["schema"], 0)?;
    }
    if operation["media_types"]["response"]
        .as_array()
        .is_some_and(|media| media.iter().any(|kind| kind != "application/json"))
    {
        return Err("Only JSON response media types are supported in this slice".into());
    }
    let target = operation_target(definition, operation)?;
    if definition["operations"].as_array().is_some_and(|ops| {
        ops.iter().any(|other| {
            other["id"] != operation["id"]
                && other["operation_kind"] != "inbound"
                && other["method"] == operation["method"]
                // Unescaped static paths must suffix the final path. Avoid reparsing
                // every unrelated endpoint; encoded/non-ASCII forms use full comparison.
                && other["path"].as_str().is_some_and(|path| {
                    !path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&b))
                        || target.path().ends_with(path)
                })
                && operation_target(definition, other).is_ok_and(|url| url == target)
        })
    }) {
        return Err("Conflicting documented contracts for the same canonical outbound request; resolve before execution".into());
    }
    Ok(target)
}

/// The canonical destination used for conflict identity and by every executable route.
fn operation_target(definition: &Value, operation: &Value) -> Result<url::Url, String> {
    let server = if let Some(servers) = operation.get("effective_servers") {
        let servers = servers.as_array().filter(|a| a.len() == 1).ok_or(
            "Select one explicit operation server; multiple or unresolved servers are unsupported",
        )?;
        if servers[0].get("variables").is_some() {
            return Err("Server variables require later contract support".into());
        }
        servers[0]["url"]
            .as_str()
            .ok_or("Missing operation server")?
    } else {
        let servers = definition["servers"]
            .as_array()
            .filter(|a| a.len() == 1)
            .ok_or("Select one explicit API server")?;
        servers[0].as_str().ok_or("Missing server")?
    };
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
    let base = base_url(server)?;
    let target = base_url(&format!("{}{}", base.as_str().trim_end_matches('/'), path))?;
    if target.origin() != base.origin() {
        return Err("Operation changes the approved API origin".into());
    }
    Ok(target)
}

/// Reject constraints the existing native body validator cannot enforce; never guess them away.
fn supported_json_schema(schema: &Value, depth: usize) -> Result<(), String> {
    if schema.is_null() {
        return Ok(());
    }
    let map = schema
        .as_object()
        .filter(|_| depth <= 16)
        .ok_or("Unsupported JSON schema shape or depth")?;
    for key in map.keys() {
        if ![
            "type",
            "properties",
            "required",
            "enum",
            "items",
            "description",
            "title",
            "default",
            "example",
            "examples",
            "deprecated",
        ]
        .contains(&key.as_str())
            && !key.starts_with("x-")
        {
            return Err(format!(
                "Unsupported JSON schema constraint {key}; retained for later contract support"
            ));
        }
    }
    if let Some(kind) = map.get("type") {
        if !kind.as_str().is_some_and(|kind| {
            [
                "object", "array", "string", "boolean", "integer", "number", "null",
            ]
            .contains(&kind)
        }) {
            return Err("Unsupported JSON schema type".into());
        }
    }
    if let Some(required) = map.get("required") {
        if required
            .as_array()
            .is_none_or(|a| a.iter().any(|v| !v.is_string()))
        {
            return Err("Invalid JSON schema required list".into());
        }
    }
    if map
        .get("enum")
        .is_some_and(|v| v.as_array().is_none_or(|a| a.is_empty()))
    {
        return Err("Invalid JSON schema enum".into());
    }
    if let Some(properties) = map.get("properties") {
        for property in properties
            .as_object()
            .ok_or("Invalid JSON schema properties")?
            .values()
        {
            supported_json_schema(property, depth + 1)?;
        }
    }
    if let Some(items) = map.get("items") {
        supported_json_schema(items, depth + 1)?;
    }
    Ok(())
}

fn operation<'a>(definition: &'a Value, id: &str) -> Result<&'a Value, String> {
    definition["operations"]
        .as_array()
        .and_then(|ops| ops.iter().find(|op| op["id"] == id))
        .ok_or_else(|| "Unknown API operation".to_string())
}

fn reviewed_read(stored: &Stored, definition: &Value, id: &str) -> bool {
    operation(definition, id).is_ok_and(|op| {
        op["read_only"] == true && ["GET", "POST"].contains(&op["method"].as_str().unwrap_or(""))
    }) && stored.record.values["reviewed_reads"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|v| v == id))
}

fn validate_json_input(value: &Value, schema: &Value, depth: usize) -> Result<(), String> {
    if depth > 16 {
        return Err("Request body exceeds the supported nesting depth".into());
    }
    if schema["enum"]
        .as_array()
        .is_some_and(|values| !values.contains(value))
    {
        return Err("Request value is not in its documented enum".into());
    }
    let valid = match schema["type"].as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("boolean") => value.is_boolean(),
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("number") => value.is_number(),
        Some("null") => value.is_null(),
        None => true,
        _ => return Err("Unsupported request-body schema type".into()),
    };
    if !valid {
        return Err("Request body does not match its documented JSON type".into());
    }
    if let Some(required) = schema["required"].as_array() {
        for key in required {
            if value
                .get(key.as_str().ok_or("Invalid required property")?)
                .is_none()
            {
                return Err("Request body is missing a required property".into());
            }
        }
    }
    if let Some(properties) = schema["properties"].as_object() {
        for (name, child) in properties {
            if let Some(value) = value.get(name) {
                validate_json_input(value, child, depth + 1)?;
            }
        }
    }
    if let Some(values) = value.as_array() {
        for value in values {
            validate_json_input(value, &schema["items"], depth + 1)?;
        }
    }
    Ok(())
}

fn prepare_request(
    definition: &Value,
    id: &str,
    arguments: Value,
    values: &Value,
) -> Result<NativeRequest, String> {
    let mut url = route(definition, id)?;
    let op = operation(definition, id)?;
    let args = arguments
        .as_object()
        .ok_or("Operation arguments must be a JSON object")?;
    if args
        .keys()
        .any(|key| !["body", "path", "query", "headers"].contains(&key.as_str()))
    {
        return Err(
            "Unknown argument field; approval, URL and method cannot be supplied by the model"
                .into(),
        );
    }
    for name in ["path", "query", "headers"] {
        if args
            .get(name)
            .is_some_and(|value| value.as_object().is_none_or(|map| !map.is_empty()))
        {
            return Err(
                "Parameterized paths, query and headers require the later serialization slice"
                    .into(),
            );
        }
    }
    let body = match args.get("body") {
        Some(value) => {
            let media = &op["request_body"]["content"]["application/json"];
            if !media.is_object() {
                return Err("Operation does not declare an inline JSON request body".into());
            }
            validate_json_input(value, &media["schema"], 0)?;
            let bytes = serde_json::to_vec(value).map_err(|_| "Invalid JSON body")?;
            if bytes.len() > 256 * 1024 {
                return Err("Request exceeds 256 KiB; submit a smaller proposal".into());
            }
            Some(Zeroizing::new(bytes))
        }
        None if op["request_body"]["required"] == true => {
            return Err("Operation requires a JSON body".into())
        }
        None => None,
    };
    let method = reqwest::Method::from_bytes(op["method"].as_str().unwrap_or("").as_bytes())
        .map_err(|_| "Invalid method")?;
    let (headers, query) = builder::fixed_inputs(definition, op, values)?;
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    Ok(NativeRequest {
        method,
        url,
        body,
        headers,
        auth: auth::plan(definition, op, values)?,
        approved_change: false,
        expires: None,
    })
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
            ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.octets() == [100, 100, 100, 200]
        }
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(|ip| forbidden_address(IpAddr::V4(ip)))
            .unwrap_or(
                ip.is_unspecified()
                    || ip.is_multicast()
                    || ip.is_unicast_link_local()
                    || ip.segments() == [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254],
            ),
    }
}

#[cfg(test)]
#[path = "custom_integrations_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "custom_integrations_issue_23_tests.rs"]
mod issue_23_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_24_tests.rs"]
mod issue_24_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_25_tests.rs"]
mod issue_25_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_26_tests.rs"]
mod issue_26_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_27_tests.rs"]
mod issue_27_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_28_tests.rs"]
mod issue_28_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_28_auth_tests.rs"]
mod issue_28_auth_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_28_lifecycle_tests.rs"]
mod issue_28_lifecycle_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_28_sanitization_tests.rs"]
mod issue_28_sanitization_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_28_swagger_tests.rs"]
mod issue_28_swagger_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_28_review_tests.rs"]
mod issue_28_review_tests;
