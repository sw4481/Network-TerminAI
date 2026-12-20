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

#[cfg(test)]
#[path = "custom_integrations_issue_32_tests.rs"]
mod issue_32_tests;

#[path = "custom_integrations_auth.rs"]
mod auth;
#[path = "custom_integrations_builder.rs"]
pub mod builder;
#[path = "custom_integrations_endpoint.rs"]
mod endpoint;
#[path = "custom_integrations_files.rs"]
pub(crate) mod files;
#[path = "custom_integrations_serialization.rs"]
mod serialization;
pub use files::FileHandle;

pub const ID_PREFIX: &str = "custom-integration-";
const MAX_DEFINITION_BYTES: usize = 4 * 1024 * 1024;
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
    #[serde(default)]
    pub active_values: Value,
    #[serde(default)]
    pub active_revision: Option<u64>,
    #[serde(default)]
    pub active_tested: bool,
    #[serde(default)]
    pub replacement_review: Value,
    #[serde(default)]
    pub test_receipt: Option<String>,
    #[serde(default)]
    pub has_pending_replacement: bool,
    #[serde(default)]
    pub active_recovery: Option<String>,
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
    #[serde(default)]
    active_connection: Option<ConnectionState>,
    #[serde(default)]
    test_receipt: Option<String>,
    #[serde(default)]
    retired_secret_ids: Vec<String>,
}

/// Immutable connection half of the active definition. Never serialized to IPC.
#[derive(Clone, Serialize, Deserialize)]
struct ConnectionState {
    values: Value,
    configured: bool,
    secret_id: Option<String>,
    generation: u64,
    credential_context: Option<String>,
    no_auth: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    revision: u64,
    generation: u64,
    credential_version: String,
    vault_session: String,
    #[serde(default)]
    secret_id: Option<String>,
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
    pub content_type: Option<String>,
    pub serialized_body: Value,
    pub body_sha256: Option<String>,
    pub files: Vec<FileHandle>,
    pub summary: String,
    pub expires_at_ms: u64,
}

// Not deserializable or cloneable: the native snapshot is consumed by one dispatch.
struct NativeRequest {
    method: reqwest::Method,
    url: url::Url,
    body: Option<Zeroizing<Vec<u8>>>,
    content_type: Option<String>,
    responses: Value,
    response_media: Value,
    public_body: Value,
    serialized_body: Value,
    files: Vec<FileHandle>,
    headers: reqwest::header::HeaderMap,
    auth: auth::Plan,
    approved_change: bool,
    expires: Option<Instant>,
}

#[derive(Clone)]
pub struct Runtime {
    db: Arc<Mutex<Connection>>,
    vault: Arc<VaultState>,
    files: Arc<Mutex<files::Store>>,
}

impl Runtime {
    pub fn new(db: Arc<Mutex<Connection>>, vault: Arc<VaultState>) -> Result<Self, String> {
        Ok(Self {
            db,
            vault,
            files: Arc::new(Mutex::new(files::Store::default())),
        })
    }

    pub(crate) fn with_files(mut self, files: Arc<Mutex<files::Store>>) -> Self {
        self.files = files;
        self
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
        Ok((Self::decode(&text)?, text))
    }

    fn decode(text: &str) -> Result<Stored, String> {
        let mut stored: Stored =
            serde_json::from_str(text).map_err(|_| "Invalid integration state")?;
        // Old configure replaced the only connection and disabled the active
        // definition. Never invent its missing connection from that candidate.
        if let Some(active) = &stored.record.active {
            if stored.active_connection.is_none() {
                let matching = stored.record.configured
                    && stored
                        .active_stamp
                        .as_ref()
                        .is_some_and(|s| s.generation == stored.generation)
                    && stored.credential_context.as_ref().map_or_else(
                        || active == &stored.record.draft,
                        |old| {
                            auth::context(active, &stored.record.values)
                                .is_ok_and(|current| auth::compatible_context(old, &current))
                        },
                    );
                if matching {
                    stored.active_connection = Some(Self::connection(&stored));
                } else {
                    stored.record.enabled = false;
                    stored.record.architect_enabled = false;
                }
            }
        }
        if let Some(stamp) = &mut stored.tested {
            if stamp.secret_id.is_none() && !stored.no_auth {
                stamp.secret_id = stored.secret_id.clone();
            }
        }
        if let Some(stamp) = &mut stored.active_stamp {
            if stamp.secret_id.is_none() {
                stamp.secret_id = stored
                    .active_connection
                    .as_ref()
                    .and_then(|c| c.secret_id.clone());
            }
        }
        Ok(stored)
    }

    fn connection(stored: &Stored) -> ConnectionState {
        ConnectionState {
            values: stored.record.values.clone(),
            configured: stored.record.configured,
            secret_id: stored.secret_id.clone(),
            generation: stored.generation,
            credential_context: stored.credential_context.clone(),
            no_auth: stored.no_auth,
        }
    }

    fn active_view(stored: &Stored) -> Result<Stored, String> {
        let connection = stored
            .active_connection
            .as_ref()
            .ok_or("Integration is not active")?;
        let mut active = stored.clone();
        active.record.draft = stored
            .record
            .active
            .clone()
            .ok_or("Integration is not active")?;
        active.record.values = connection.values.clone();
        active.record.configured = connection.configured;
        active.secret_id = connection.secret_id.clone();
        active.generation = connection.generation;
        active.credential_context = connection.credential_context.clone();
        active.no_auth = connection.no_auth;
        Ok(active)
    }

    fn installed_credential_owner(stored: &Stored) -> Option<(&Value, &Value)> {
        let secret = stored.secret_id.as_ref()?;
        let active = stored.active_connection.as_ref()?;
        if active.secret_id.as_ref() != Some(secret) {
            return None;
        }
        Some((stored.record.active.as_ref()?, &active.values))
    }

    fn retire(stored: &mut Stored, secret: Option<String>) {
        if let Some(id) = secret {
            if stored.secret_id.as_ref() != Some(&id)
                && stored
                    .active_connection
                    .as_ref()
                    .and_then(|c| c.secret_id.as_ref())
                    != Some(&id)
                && !stored.retired_secret_ids.contains(&id)
            {
                stored.retired_secret_ids.push(id);
            }
        }
    }

    fn cleanup_retired(&self, id: &str, outcome: &str) -> Result<(), String> {
        let (mut stored, old) = self.load(id)?;
        let previous = stored.retired_secret_ids.clone();
        let mut failed = false;
        stored.retired_secret_ids.retain(|id| {
            if stored.secret_id.as_ref() == Some(id)
                || stored
                    .active_connection
                    .as_ref()
                    .and_then(|c| c.secret_id.as_ref())
                    == Some(id)
            {
                return false; // A live reference is never deleted.
            }
            match self.vault.store.delete_secret_strict(&self.db.lock(), id) {
                Ok(()) | Err(crate::vault::VaultError::SecretNotFound) => false,
                Err(_) => {
                    failed = true;
                    true
                }
            }
        });
        if previous != stored.retired_secret_ids {
            self.write(&stored, Some(&old)).map_err(|_| {
                format!("{outcome}; credential cleanup bookkeeping changed; refresh and retry")
            })?;
        }
        if failed {
            return Err(format!("{outcome}; obsolete credential ciphertext cleanup failed. Revoked references remain tracked; retry saving configuration or clearing credentials."));
        }
        Ok(())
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
                vault_session: {
                    static SESSION: std::sync::LazyLock<String> =
                        std::sync::LazyLock::new(|| uuid::Uuid::new_v4().to_string());
                    SESSION.clone()
                },
                secret_id: None,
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
            secret_id: Some(secret.to_owned()),
        })
    }

    fn public(&self, stored: &Stored) -> Record {
        let mut record = stored.record.clone();
        let grounding_matches = record
            .builder
            .as_ref()
            .and_then(|state| state.get("prose_grounding"))
            .filter(|proof| proof.is_object())
            .map(|proof| builder::prose::matches_draft(&record.draft, proof));
        if let Some(matches) = grounding_matches {
            if let Some(proof) = record
                .builder
                .as_mut()
                .and_then(|state| state.get_mut("prose_grounding"))
            {
                proof["matches_draft"] = json!(matches);
            }
        }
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
        record.authentication["endpoint_options"] = endpoint::options(&record.draft);
        record.authentication["endpoint_binding_required"] =
            json!(record.draft["endpoint_binding_required"] == true);
        record.authentication["endpoint_binding_error"] = json!(endpoint::error(&record.draft));
        if stored.secret_id.is_some() {
            let previous = stored.credential_context.clone().or_else(|| {
                record
                    .active
                    .as_ref()
                    .and_then(|d| auth::context(d, &record.values).ok())
            });
            let changed = auth::context(&record.draft, &record.values).map_or(true, |current| {
                previous
                    .as_ref()
                    .is_none_or(|old| !auth::compatible_context(old, &current))
            });
            record.authentication["requires_reentry"] = json!(changed);
            if changed {
                record.authentication["reentry_reason"] = json!("Destination/authentication requirements changed; configure credentials for changed realms. Untouched compatible credentials are preserved.");
            }
        }
        record.active_values = stored
            .active_connection
            .as_ref()
            .map(|c| c.values.clone())
            .unwrap_or(Value::Null);
        record.active_revision = stored.active_stamp.as_ref().map(|s| s.revision);
        record.active_tested = self.check_active(stored).is_ok();
        record.active_recovery = (record.active.is_some() && stored.active_connection.is_none())
            .then(|| "The legacy installed connection cannot be recovered safely. Configure, test and explicitly activate the candidate, then enable it.".to_owned());
        record.test_receipt = if record.tested {
            stored.test_receipt.clone()
        } else {
            None
        };
        record.replacement_review = Self::replacement_review(stored);
        let credentials_changed = stored.active_connection.as_ref().is_some_and(|active| {
            stored.secret_id != active.secret_id
                || (!stored.no_auth
                    && stored.secret_id.as_ref().is_none_or(|id| {
                        self.vault
                            .store
                            .secret_version(&self.db.lock(), id)
                            .ok()
                            .as_ref()
                            != stored
                                .active_stamp
                                .as_ref()
                                .map(|stamp| &stamp.credential_version)
                    }))
        });
        record.has_pending_replacement = record.active.is_some()
            && (credentials_changed
                || stored
                    .active_stamp
                    .as_ref()
                    .is_none_or(|stamp| stamp.revision != record.revision)
                || stored.active_connection.as_ref().is_none_or(|active| {
                    active.generation != stored.generation
                        || active.values != record.values
                        || active.no_auth != stored.no_auth
                        || active.configured != record.configured
                })
                || record.active.as_ref() != Some(&record.draft));
        if record.replacement_review.is_object() {
            record.replacement_review["auth"]["credentials_changed"] = json!(credentials_changed);
            record.replacement_review["configuration_generation_changed"] = json!(stored
                .active_connection
                .as_ref()
                .is_some_and(|active| active.generation != stored.generation));
            if credentials_changed {
                record.replacement_review["auth"]["changed"] = json!(true);
                for op in record.draft["operations"].as_array().into_iter().flatten() {
                    record.replacement_review["new_authority"].as_array_mut().unwrap().push(json!({"operation_id":op["id"],"reason":"Credential identity/version changed; review the replacement principal"}));
                }
            }
        }
        record
    }

    fn replacement_review(stored: &Stored) -> Value {
        let Ok(active) = Self::active_view(stored) else {
            return Value::Null;
        };
        let before = &active.record.draft;
        let after = &stored.record.draft;
        let operations = |d: &Value| d["operations"].as_array().cloned().unwrap_or_default();
        // ponytail: pairwise review is bounded by the 4 MiB definition limit;
        // index operation IDs if measured review latency warrants it.
        let old = operations(before);
        let new = operations(after);
        let added = new
            .iter()
            .filter(|op| !old.iter().any(|p| p["id"] == op["id"]))
            .cloned()
            .collect::<Vec<_>>();
        let removed = old
            .iter()
            .filter(|op| !new.iter().any(|p| p["id"] == op["id"]))
            .cloned()
            .collect::<Vec<_>>();
        let mut changed = Vec::new();
        let mut effects = Vec::new();
        let mut authority = Vec::new();
        let classification = |op: &Value, values: &Value| json!({"method":op["method"],"read_only":op["read_only"],"automatic_read":op["read_only"] == true && values["reviewed_reads"].as_array().is_some_and(|a| a.contains(&op["id"]))});
        let before_auth = auth::context(before, &active.record.values)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null);
        let after_auth = auth::context(after, &stored.record.values)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null);
        let settings = |d: &Value, values: &Value| json!({"fields":d["fields"],"values":values["settings"],"tls":values["tls"]});
        let before_settings = settings(before, &active.record.values);
        let after_settings = settings(after, &stored.record.values);
        for op in &new {
            let previous = old.iter().find(|p| p["id"] == op["id"]);
            if let Some(previous) = previous {
                if previous != op {
                    changed.push(json!({"operation_id":op["id"],"before":previous,"after":op}));
                }
                let left = classification(previous, &active.record.values);
                let right = classification(op, &stored.record.values);
                if left != right {
                    effects.push(json!({"operation_id":op["id"],"before":left,"after":right}));
                }
            }
            if previous != Some(op)
                || before_auth != after_auth
                || before_settings != after_settings
            {
                authority.push(json!({"operation_id":op["id"],"reason":if previous.is_none() {"Added documented operation"} else {"Operation, destination, authentication, settings or side-effect authority changed; review before replacement"}}));
            } else if previous.is_some_and(|p| {
                classification(p, &active.record.values)
                    != classification(op, &stored.record.values)
            }) {
                authority.push(
                    json!({"operation_id":op["id"],"reason":"Automatic-read authority changed"}),
                );
            }
        }
        let destinations = |d: &Value, values: &Value| {
            let mut result = std::collections::BTreeSet::new();
            for op in operations(d) {
                if let Some(id) = op["id"].as_str() {
                    if let Ok(url) = route(d, id) {
                        result.insert(url.to_string());
                    }
                    if let Ok(plan) = auth::plan(d, &op, values) {
                        if let Some(url) = plan.oauth["token_url"].as_str() {
                            result.insert(url.to_owned());
                        }
                    }
                }
            }
            result.into_iter().collect::<Vec<_>>()
        };
        let before_destinations = destinations(before, &active.record.values);
        let after_destinations = destinations(after, &stored.record.values);
        json!({"operations":{"added":added,"removed":removed,"changed":changed},
            "destinations":{"changed":before_destinations != after_destinations,"before":before_destinations,"after":after_destinations},
            "auth":{"changed":before_auth != after_auth,"before":before_auth,"after":after_auth,"requires_reentry":stored.credential_context.as_ref().is_some_and(|old|auth::context(after,&stored.record.values).map_or(true,|current|!auth::compatible_context(old,&current)))},
            "settings":{"changed":before_settings != after_settings,"before":before_settings,"after":after_settings},
            "side_effects":effects,"new_authority":authority})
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
                active_values: Value::Null,
                active_revision: None,
                active_tested: false,
                replacement_review: Value::Null,
                test_receipt: None,
                has_pending_replacement: false,
                active_recovery: None,
            },
            secret_id: None,
            generation: 0,
            revocation_epoch: 0,
            architect_epoch: 0,
            tested: None,
            active_stamp: None,
            credential_context: None,
            no_auth: false,
            active_connection: None,
            test_receipt: None,
            retired_secret_ids: Vec::new(),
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
            || definition.get("endpoint_binding").is_some()
            || definition["endpoint_binding_required"] == true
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
            .map(|text| Ok(self.public(&Self::decode(&text)?)))
            .collect()
    }

    pub fn configure(
        &self,
        id: &str,
        mut values: Value,
        credentials: Value,
    ) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        for key in ["vault_envelope_id", "reviewed_reads"] {
            if values.get(key).is_none() {
                if let Some(previous) = stored.record.values.get(key) {
                    values[key] = previous.clone();
                }
            }
        }
        let mut settings_values = stored.record.values["settings"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        settings_values.retain(|id, _| {
            stored.record.draft["fields"]
                .as_array()
                .is_some_and(|fields| fields.iter().any(|f| f["source_id"] == id.as_str()))
        });
        if let Some(supplied) = values.get("settings") {
            settings_values.extend(
                supplied
                    .as_object()
                    .ok_or("Settings must be a typed JSON object")?
                    .clone(),
            );
        }
        values["settings"] = json!(settings_values);
        let settings = builder::settings(&stored.record.draft, &values)?;
        if values.get("auth").is_none() {
            values["auth"] = stored
                .record
                .values
                .get("auth")
                .cloned()
                .unwrap_or(json!({}));
            if let Some(selections) = values["auth"]["selections"].as_object_mut() {
                selections.retain(|id, _| {
                    stored.record.draft["operations"]
                        .as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op["id"] == id.as_str()))
                });
            }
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
        let mut canonical = json!({"vault_envelope_id":envelope,"reviewed_reads":reads,"settings":settings,"auth":authentication,"tls":tls});
        if stored.record.draft["coverage"]["kind"] == "prose_unproven" {
            let compatible = stored.record.values["prose_inventory_ack"] == true
                && stored.record.values["prose_inventory_revision"] == stored.record.revision
                && stored
                    .record
                    .builder
                    .as_ref()
                    .and_then(|state| state.get("prose_grounding"))
                    .is_some_and(|proof| {
                        builder::prose::matches_draft(&stored.record.draft, proof)
                    });
            canonical["prose_inventory_ack"] = json!(values
                .get("prose_inventory_ack")
                .map_or(compatible, |value| value == true));
            canonical["prose_inventory_revision"] = json!(stored.record.revision);
        }
        let context = auth::context(&stored.record.draft, &canonical)?;
        // Legacy flat ciphertext has no scheme namespace. Its immutable
        // installed owner, when the reference matches exactly, supplies the
        // original realm before we compare it with a mutable candidate.
        let previous_context = Self::installed_credential_owner(&stored)
            .and_then(|(definition, values)| auth::context(definition, values).ok())
            .or_else(|| stored.credential_context.clone());
        let previous = stored.secret_id.clone();
        let compatible = previous_context
            .as_ref()
            .is_some_and(|old| auth::compatible_context(old, &context));
        let mut secrets = if stored.record.configured {
            // Missing/corrupt ciphertext can be replaced with a complete fresh
            // payload; the required-field merge still rejects blank reuse.
            self.read_credentials(&stored).unwrap_or_default()
        } else {
            auth::Secrets::default()
        };
        let previous_payload = Zeroizing::new(
            serde_json::to_vec(&secrets).map_err(|_| "Invalid native credential payload")?,
        );
        if let Some(previous) = &previous_context {
            secrets.retain_compatible(previous, &context);
        } else {
            secrets = auth::Secrets::default();
        }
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
        let bytes = Zeroizing::new(
            serde_json::to_vec(&secrets).map_err(|_| "Invalid native credential payload")?,
        );
        let reuse = !no_auth && compatible && previous.is_some() && *bytes == *previous_payload;
        stored.secret_id = if no_auth {
            None
        } else if reuse {
            previous.clone()
        } else {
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
        stored.generation = stored
            .generation
            .checked_add(1)
            .ok_or("Configuration generation exhausted")?;
        stored.tested = None;
        Self::retire(&mut stored, previous);
        if let Err(error) = self.write(&stored, Some(&old)) {
            if !reuse {
                if let Some(id) = &stored.secret_id {
                    if self
                        .vault
                        .store
                        .delete_secret_strict(&self.db.lock(), id)
                        .is_err()
                    {
                        return Err(format!("{error}; draft was not saved and newly allocated credential ciphertext cleanup failed; remove the unused integration-owned entry in Vault"));
                    }
                }
            }
            return Err(error);
        }
        self.cleanup_retired(id, "Draft configuration saved")?;
        Ok(self.public(&stored))
    }

    pub fn clear_credentials(&self, id: &str) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        let mut previous = stored.secret_id.take().into_iter().collect::<HashSet<_>>();
        if let Some(active) = &mut stored.active_connection {
            previous.extend(active.secret_id.take());
            active.configured = false;
            active.no_auth = false;
            active.credential_context = None;
        }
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
        for id in previous {
            Self::retire(&mut stored, Some(id));
        }
        stored.test_receipt = None;
        // Persist revocation and retired references before any keyring cleanup.
        self.write(&stored, Some(&old))?;
        self.cleanup_retired(id, "Credentials revoked")?;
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
        let owner = Self::installed_credential_owner(stored);
        let known = owner.is_some()
            || stored.credential_context.as_ref().is_some_and(|previous| {
                auth::context(&stored.record.draft, &stored.record.values)
                    .is_ok_and(|current| auth::compatible_context(previous, &current))
            });
        let (definition, values) = owner.unwrap_or((&stored.record.draft, &stored.record.values));
        secrets.bind_legacy(definition, values, known)?;
        Ok(secrets)
    }

    /// Compatibility for trusted native callers needing the sanitized API response.
    pub async fn test_connection(&self, id: &str) -> Result<Value, String> {
        self.test_snapshot(id).await.map(|(result, _)| result)
    }

    pub async fn test_candidate(&self, id: &str) -> Result<Value, String> {
        self.test_snapshot(id).await.map(|(_, receipt)| receipt)
    }

    async fn test_snapshot(&self, id: &str) -> Result<(Value, Value), String> {
        let (mut stored, old) = self.load(id)?;
        // A newer attempt supersedes all earlier completions, even when the
        // definition/configuration is identical and the newer test fails.
        let receipt = uuid::Uuid::new_v4().to_string();
        stored.tested = None;
        stored.test_receipt = Some(receipt.clone());
        self.write(&stored, Some(&old))?;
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
        if previous
            .as_ref()
            .is_none_or(|old| !auth::compatible_context(old, &current))
        {
            return Err("Draft destination or authentication context changed; re-enter credentials and configure before testing".into());
        }
        builder::settings(&stored.record.draft, &stored.record.values)?;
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
            None,
        )?;
        let result = self.fetch(&stored, request, &stamp, None).await?;
        let (mut current, old) = self.load(id)?;
        if self.stamp(&current, current.record.revision)? != stamp
            || current.test_receipt.as_ref() != Some(&receipt)
        {
            return Err("Configuration or test attempt changed during the connection test".into());
        }
        current.tested = Some(stamp);
        self.write(&current, Some(&old))?;
        Ok((
            result,
            json!({"ok":true,"revision":current.record.revision,"test_receipt":receipt,
            "message":"Connection succeeded for the reviewed test operation. This does not verify every API in the inventory."}),
        ))
    }

    /// Trusted Rust compatibility convenience; never exposed to renderer/model IPC.
    pub fn activate(&self, id: &str) -> Result<Record, String> {
        self.activate_snapshot(id, None)
    }

    pub fn activate_checked(
        &self,
        id: &str,
        expected_revision: u64,
        test_receipt: &str,
    ) -> Result<Record, String> {
        self.activate_snapshot(id, Some((expected_revision, test_receipt)))
    }

    fn activate_snapshot(&self, id: &str, expected: Option<(u64, &str)>) -> Result<Record, String> {
        let (mut stored, old) = self.load(id)?;
        if let Some((revision, receipt)) = expected {
            if stored.record.revision != revision || stored.test_receipt.as_deref() != Some(receipt)
            {
                return Err(
                    "Draft or test receipt changed; reopen, test and review this exact revision"
                        .into(),
                );
            }
        }
        builder::prose::activation_coverage(
            &stored.record.draft,
            &stored.record.values,
            stored.record.revision,
            stored
                .record
                .builder
                .as_ref()
                .and_then(|state| state.get("prose_grounding")),
        )?;
        let stamp = self.stamp(&stored, stored.record.revision)?;
        if stored.tested.as_ref() != Some(&stamp) {
            return Err(
                "Run a successful connection test for this exact draft and configuration first"
                    .into(),
            );
        }
        let previous = stored
            .active_connection
            .as_ref()
            .and_then(|c| c.secret_id.clone());
        stored.active_connection = Some(Self::connection(&stored));
        stored.record.active = Some(stored.record.draft.clone());
        Self::retire(&mut stored, previous);
        stored.revocation_epoch = stored
            .revocation_epoch
            .checked_add(1)
            .ok_or("Run revocation epoch exhausted")?;
        if expected.is_none() || stored.active_stamp.is_none() {
            stored.record.enabled = true;
        }
        stored.active_stamp = Some(stamp);
        stored.test_receipt = None;
        self.write(&stored, Some(&old))?;
        self.cleanup_retired(id, "Integration activated")?;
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
        let current = self.stamp(&Self::active_view(stored)?, active.revision)?;
        if current.generation != active.generation
            || current.credential_version != active.credential_version
            || current.secret_id != active.secret_id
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
                                if let Ok(plan) =
                                    auth::plan(&active, operation, &record.active_values)
                                {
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

    /// Documentation collection must never reuse a known product or token recipient,
    /// including a candidate that has not replaced the installed connection yet.
    pub(super) fn documentation_excluded_origins(&self) -> Result<HashSet<String>, String> {
        let mut origins = HashSet::new();
        for record in self.list()? {
            let mut versions = vec![(&record.draft, &record.values, record.configured)];
            if let Some(active) = record.active.as_ref() {
                versions.push((active, &record.active_values, true));
            }
            for (definition, values, configured) in versions {
                if let Some(url) = definition["endpoint_binding"]["api_base_url"]
                    .as_str()
                    .and_then(|text| url::Url::parse(text).ok())
                {
                    origins.insert(url.origin().ascii_serialization());
                }
                if !configured {
                    continue;
                }
                for operation in definition["operations"].as_array().into_iter().flatten() {
                    if let Ok(url) = endpoint::server(definition, operation) {
                        origins.insert(url.origin().ascii_serialization());
                    }
                    if let Ok(plan) = auth::plan(definition, operation, values) {
                        if matches!(plan.kind, auth::Kind::OAuth { .. }) {
                            if let Some(url) = plan.oauth["token_url"]
                                .as_str()
                                .and_then(|text| base_url(text).ok())
                            {
                                origins.insert(url.origin().ascii_serialization());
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
        let stored = Self::active_view(&stored)?;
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
                let contract = &operation["documented_contract"];
                let description = contract["description"]
                    .as_str()
                    .or_else(|| operation["description"].as_str())
                    .unwrap_or("");
                let response_descriptions = contract["responses"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(status, response)| {
                        response["description"].as_str().map(|text| (status.clone(), json!(text)))
                    })
                    .collect::<serde_json::Map<_, _>>();
                let extensions = contract
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(name, _)| name.starts_with("x-"))
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect::<serde_json::Map<_, _>>();
                let mut entry = json!({"id": id, "method": operation["method"], "path": operation["path"],
                "summary": operation["summary"].as_str().unwrap_or(id),
                "read_only": reviewed && operation["read_only"] == true,
                "executable": reviewed && operation["read_only"] == true && route(definition, id).is_ok() && auth::plan(definition,operation,&stored.record.values).is_ok(),
                "can_change": !(reviewed && operation["read_only"] == true) && route(definition, id).is_ok() && auth::plan(definition,operation,&stored.record.values).is_ok(),
                "parameters": operation["parameters"].as_array().into_iter().flatten()
                    .filter(|parameter| !auth::is_auth_parameter(definition,operation,parameter)).cloned().collect::<Vec<_>>(),
                "request_body": serialization::request_body(operation).unwrap_or_else(|_|operation["request_body"].clone()),
                "unsupported_reason": route(definition,id).err()});
                if !description.is_empty()
                    || !response_descriptions.is_empty()
                    || !extensions.is_empty()
                    || operation["effective_security"].as_array().is_some_and(|items| !items.is_empty())
                {
                    // Documentary claims stay nested data; they never overwrite
                    // native availability flags or expose configured connection values.
                    entry["documentation"] = json!({
                        "description":description,
                        "security_requirements":operation["effective_security"],
                        "response_descriptions":response_descriptions,
                        "extensions":extensions
                    });
                }
                entry
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"id": stored.record.id, "revision": binding.stamp.revision,
            "name": definition["name"], "instructions": definition["instructions"].as_str().unwrap_or("Use the reviewed catalog."),
            "operations": operations, "files": self.list_files(&binding.id)?,
            "serialization": "Path: simple/label/matrix; query: form, spaceDelimited/pipeDelimited arrays, flat deepObject; headers: simple. Swagger scalar/array csv/ssv/tsv/pipes/multi where documented. JSON, form-urlencoded and multipart scalar/array fields; binary multipart fields require native file_handle only and exact user approval, even GET. Native settings cannot be overridden. Select a documented content_type when multiple exist. Text/XML are inert data; binary results expose native metadata, never paths or bytes. Unsupported schemas/styles remain inventoried and cannot execute."}),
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
        let stored = Self::active_view(&stored)?;
        let definition = stored
            .record
            .active
            .as_ref()
            .ok_or("Integration is not active")?;
        if !reviewed_read(&stored, definition, operation) {
            return Err("Operation requires a fresh native user approval".into());
        }
        let request = prepare_request(
            definition,
            operation,
            arguments,
            &stored.record.values,
            Some((self, binding)),
        )?;
        if !request.files.is_empty() {
            return Err("File uploads require a fresh exact native user approval".into());
        }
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
        let stored = Self::active_view(&stored)?;
        let definition = stored
            .record
            .active
            .as_ref()
            .ok_or("Integration is not active")?;
        let mut request = prepare_request(
            definition,
            operation_id,
            arguments,
            &stored.record.values,
            Some((self, binding)),
        )?;
        let deadline = Instant::now() + ttl;
        let mut public_body = std::mem::take(&mut request.public_body);
        let mut serialized_body = std::mem::take(&mut request.serialized_body);
        // Decryption is confined to preview sanitization; no credentials or
        // OAuth tokens survive the approval wait or enter the public snapshot.
        let mut public_url = json!(request.url.to_string());
        let mut public_query = json!({});
        for (name, value) in request.url.query_pairs() {
            match public_query.get_mut(name.as_ref()) {
                Some(Value::Array(items)) => items.push(json!(value)),
                Some(previous) => *previous = json!([previous.clone(), value]),
                None => public_query[name.as_ref()] = json!(value),
            }
        }
        let mut public_headers = json!({});
        for (name, value) in &request.headers {
            public_headers[name.as_str()] =
                json!(value.to_str().map_err(|_| "Invalid fixed header preview")?);
        }
        if let Some(content_type) = &request.content_type {
            public_headers["Content-Type"] = json!(content_type);
        }
        {
            let secrets = self.read_credentials(&stored)?;
            let names = auth::protected_names(&request.auth);
            for value in [
                &mut public_body,
                &mut serialized_body,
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
            content_type: request.content_type.clone(),
            serialized_body,
            body_sha256: request.body.as_ref().map(|bytes| {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(bytes.as_slice()))
            }),
            files: request.files.clone(),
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
            _ = wait_cancelled(&binding.cancelled) => Err("Change cancelled; outcome may be uncertain if dispatch began. No automatic retry was made; inspect remote state before a new proposal.".into()),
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
            content_type,
            responses,
            response_media,
            public_body: _,
            serialized_body: _,
            files,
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
        // Token I/O and DNS never extend authority. File re-reads below must
        // finish before the final admission immediately adjacent to dispatch.
        self.admit(stored, expected, binding, expires)?;
        self.verify_files(binding, &files)?;
        if !files.is_empty() && !approved_change {
            return Err("File uploads require exact native approval".into());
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
                .header(
                    reqwest::header::CONTENT_TYPE,
                    content_type.ok_or("Missing canonical request media type")?,
                )
                .body(body.to_vec());
        }
        let dispatched_error = |message: &str| -> String {
            if approved_change {
                format!("{message}. Change outcome is uncertain after dispatch. No automatic retry was made; inspect remote state before a new proposal.")
            } else {
                message.to_owned()
            }
        };
        self.admit(stored, expected, binding, expires)?;
        if token.as_ref().is_some_and(|t| Instant::now() >= t.expires) {
            return Err(
                "OAuth token expired before API dispatch; acquire again through a new request"
                    .into(),
            );
        }
        let mut response = builder.send().await.map_err(|_| {
            dispatched_error(
                "API connection failed; check the destination and trusted TLS certificate",
            )
        })?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            // Error bodies are untrusted evidence, not instructions or a reason
            // to escalate authority. Never return a truncated secret-bearing prefix.
            const MAX_ERROR: usize = 8 * 1024;
            let mut bytes = Zeroizing::new(Vec::new());
            let mut omitted = response
                .content_length()
                .filter(|length| *length > MAX_ERROR as u64)
                .map(|_| "response details omitted: exceeds 8 KiB");
            if omitted.is_none() {
                loop {
                    match response.chunk().await {
                        Ok(Some(chunk)) if bytes.len() + chunk.len() <= MAX_ERROR => {
                            bytes.extend_from_slice(&chunk);
                        }
                        Ok(Some(_)) => {
                            omitted = Some("response details omitted: exceeds 8 KiB");
                            break;
                        }
                        Ok(None) => break,
                        Err(_) => {
                            omitted = Some("response details could not be read");
                            break;
                        }
                    }
                }
            }
            self.admit(stored, expected, binding, None).map_err(|_| {
                dispatched_error("Native run authority changed while receiving the error response")
            })?;
            let mut message = format!("API returned HTTP {status}");
            if let Some(reason) = omitted {
                message.push_str(&format!("; {reason}"));
            } else if !bytes.is_empty() {
                let evidence = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .or_else(|| std::str::from_utf8(&bytes).ok().map(|text| json!(text)));
                if let Some(mut evidence) = evidence {
                    let extra = token
                        .as_ref()
                        .map(|token| vec![token.value.as_str()])
                        .unwrap_or_default();
                    let names = auth::protected_names(&auth);
                    credentials.redact(&mut evidence, &extra, &names);
                    // A numeric/boolean/null credential echo may parse as a scalar;
                    // scrub its serialized representation as well as JSON fields.
                    let mut serialized = json!(evidence.to_string());
                    credentials.redact(&mut serialized, &extra, &names);
                    let evidence = serialized.as_str().unwrap_or("[REDACTED]");
                    if evidence.len() <= 16 * 1024 {
                        message.push_str(&format!("; untrusted server response: {evidence}"));
                    } else {
                        message.push_str(
                            "; response details omitted: sanitized evidence exceeds 16 KiB",
                        );
                    }
                } else {
                    message.push_str("; binary response details omitted");
                }
            }
            return Err(dispatched_error(&message));
        }
        const MAX_RESPONSE: usize = 1024 * 1024;
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE as u64)
        {
            return Err(dispatched_error("API response exceeds 1 MiB"));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .map(|v| v.to_str().map(str::to_owned))
            .transpose()
            .map_err(|_| dispatched_error("API returned an invalid response Content-Type"))?
            .unwrap_or_default();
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
        self.admit(stored, expected, binding, None).map_err(|_| {
            dispatched_error("Native run authority changed while receiving the response")
        })?;
        let mut parts = content_type.split(';');
        let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        if mime.len() > 128
            || (!mime.is_empty()
                && (!mime.contains('/')
                    || !mime
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/!#$&^_.+-".contains(&b))))
        {
            return Err(dispatched_error(
                "API returned an unsupported response Content-Type",
            ));
        }
        // Prefer this status's contract, not a union that could include an HTML
        // error response. Swagger/legacy catalogs use their declared produces list.
        let content = responses
            .get(status.to_string())
            .or_else(|| responses.get(format!("{}XX", status / 100)))
            .or_else(|| responses.get("default"))
            .and_then(|response| response["content"].as_object());
        let declared: Vec<&str> = if let Some(content) = content {
            content.keys().map(String::as_str).collect()
        } else if responses.as_object().is_some_and(|responses| {
            responses
                .values()
                .any(|response| response.get("content").is_some())
        }) {
            // An OpenAPI success without content declarations must not inherit
            // media types from a different status's error contract.
            Vec::new()
        } else {
            response_media
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect()
        };
        let json = mime.is_empty() || mime == "application/json" || mime.ends_with("+json");
        // JSON-only success contracts must not verify an HTML editor/login page.
        // Other contracts retain the existing inert, actual-content-type projection;
        // this is not full response-schema validation.
        if !matches!(status, 204 | 205)
            && !json
            && !declared.is_empty()
            && declared.iter().all(|declared| {
                let declared = declared
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                declared == "application/json" || declared.ends_with("+json")
            })
        {
            return Err(dispatched_error(
                "API response does not match the documented response media type; check the complete API base URL including its path prefix, and whether the service returned an editor or login page",
            ));
        }
        let xml = mime == "application/xml" || mime == "text/xml" || mime.ends_with("+xml");
        let text = xml || mime.starts_with("text/");
        let extra = token
            .as_ref()
            .map(|t| vec![t.value.as_str()])
            .unwrap_or_default();
        let protected = auth::protected_names(&auth);
        let sanitize = |value: &mut Value| credentials.redact(value, &extra, &protected);
        let mut public_mime = json!(mime);
        sanitize(&mut public_mime);
        let result: Value = if bytes.is_empty() {
            Value::Null
        } else if json {
            let mut data = serde_json::from_slice(&bytes).map_err(|_| {
                dispatched_error("API response is not valid JSON for its declared content type")
            })?;
            sanitize(&mut data);
            data
        } else if text {
            for parameter in parts {
                if let Some((name, charset)) = parameter.trim().split_once('=') {
                    if name.eq_ignore_ascii_case("charset")
                        && !["utf-8", "utf8", "us-ascii"].contains(
                            &charset
                                .trim_matches('"')
                                .trim()
                                .to_ascii_lowercase()
                                .as_str(),
                        )
                    {
                        return Err(dispatched_error(
                            "Text/XML response charset is unsupported; UTF-8 is required",
                        ));
                    }
                }
            }
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| dispatched_error("Text/XML response is not valid UTF-8"))?;
            let mut text = json!(text);
            sanitize(&mut text);
            json!({"type":if xml{"xml"}else{"text"},"content_type":public_mime,"text":text})
        } else {
            self.keep_response(
                binding.ok_or_else(|| {
                    dispatched_error(
                        "Binary connection tests require a JSON or text safe test operation",
                    )
                })?,
                bytes,
                public_mime.as_str().unwrap_or("[REDACTED]").to_owned(),
            )
            .map_err(|error| dispatched_error(&error))?
        };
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
        > MAX_DEFINITION_BYTES
    {
        return Err("Definition exceeds 4 MiB; import coverage is incomplete".into());
    }
    importer::validate_reference_evidence(value)?;
    endpoint::validate(value)?;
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
    serialization::parameters(definition, operation)?;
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
    serialization::validate_body_contract(operation)?;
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
                && operation_target(definition, other).is_ok_and(|url|
                    serialization::target_identity(&url) == serialization::target_identity(&target))
        })
    }) {
        return Err("Conflicting documented contracts for the same canonical outbound request; resolve before execution".into());
    }
    Ok(target)
}

/// The canonical destination used for conflict identity and by every executable route.
fn operation_target(definition: &Value, operation: &Value) -> Result<url::Url, String> {
    let path = serialization::template_path(operation)?;
    if operation["path"].as_str().is_some_and(|p| p.contains('%'))
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.contains("//")
        || path
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "?#{}\\".contains(c))
        || path.split('/').any(|p| p == "." || p == "..")
    {
        return Err("Only unambiguous static API paths are supported in this slice".into());
    }
    endpoint::target(definition, operation, &path)
}

fn compare_json_numbers(
    left: &serde_json::Number,
    right: &serde_json::Number,
) -> Result<std::cmp::Ordering, String> {
    use std::cmp::Ordering;
    let integer = |number: &serde_json::Number| {
        number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from))
    };
    let integer_float = |integer: i128, number: &serde_json::Number| -> Result<Ordering, String> {
        let float = number
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or("Numeric limits require finite JSON numbers")?;
        // JSON integers fit i64/u64, inside i128 even when a huge float saturates.
        Ok(match integer.cmp(&(float.trunc() as i128)) {
            Ordering::Equal if float.fract() > 0.0 => Ordering::Less,
            Ordering::Equal if float.fract() < 0.0 => Ordering::Greater,
            ordering => ordering,
        })
    };
    match (integer(left), integer(right)) {
        (Some(left), Some(right)) => Ok(left.cmp(&right)),
        (Some(left), None) => integer_float(left, right),
        (None, Some(right)) => integer_float(right, left).map(Ordering::reverse),
        (None, None) => left
            .as_f64()
            .zip(right.as_f64())
            .and_then(|(left, right)| left.partial_cmp(&right))
            .ok_or_else(|| "Numeric limits require finite JSON numbers".into()),
    }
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
            "minimum",
            "maximum",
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
    for keyword in ["minimum", "maximum"] {
        if let Some(bound) = map.get(keyword) {
            if !["integer", "number"].contains(&schema["type"].as_str().unwrap_or(""))
                || !bound.is_number()
            {
                return Err(
                    "Numeric bounds require a numeric schema type and number values".into(),
                );
            }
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
        op["read_only"] == true
            && !serialization::file_operation(op)
            && ["GET", "POST"].contains(&op["method"].as_str().unwrap_or(""))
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
    if let Some(value) = value.as_number() {
        for (keyword, violation) in [
            ("minimum", std::cmp::Ordering::Less),
            ("maximum", std::cmp::Ordering::Greater),
        ] {
            if let Some(bound) = schema.get(keyword) {
                let bound = bound
                    .as_number()
                    .ok_or("Invalid documented numeric bound")?;
                if compare_json_numbers(value, bound)? == violation {
                    return Err(format!("Request value violates its documented {keyword}"));
                }
            }
        }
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
    native: Option<(&Runtime, &ReadBinding)>,
) -> Result<NativeRequest, String> {
    let mut url = route(definition, id)?;
    let op = operation(definition, id)?;
    let args = arguments
        .as_object()
        .ok_or("Operation arguments must be a JSON object")?;
    if serde_json::to_vec(args)
        .map_err(|_| "Invalid operation arguments")?
        .len()
        > serialization::MAX_REQUEST
    {
        return Err("Operation arguments exceed 256 KiB".into());
    }
    if args
        .keys()
        .any(|key| !["body", "path", "query", "headers", "content_type"].contains(&key.as_str()))
    {
        return Err(
            "Unknown argument field; approval, URL and method cannot be supplied by the model"
                .into(),
        );
    }
    let (serialized_url, headers) = serialization::inputs(definition, op, args, values, url)?;
    url = serialized_url;
    serialization::check_resolved_route(definition, op, &url)?;
    let body = serialization::body(op, args, native)?;
    let method = reqwest::Method::from_bytes(op["method"].as_str().unwrap_or("").as_bytes())
        .map_err(|_| "Invalid method")?;
    Ok(NativeRequest {
        method,
        url,
        body: body.bytes,
        content_type: body.content_type,
        responses: op["documented_contract"]["responses"].clone(),
        response_media: op["media_types"]["response"].clone(),
        public_body: body.public,
        serialized_body: body.serialized,
        files: body.files,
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

#[cfg(test)]
#[path = "custom_integrations_issue_31_tests.rs"]
mod issue_31_tests;

#[cfg(test)]
#[path = "custom_integrations_issue_33_tests.rs"]
mod issue_33_tests;

#[cfg(test)]
#[path = "custom_integrations_n8n_tests.rs"]
mod n8n_tests;

#[cfg(test)]
#[path = "custom_integrations_endpoint_tests.rs"]
mod endpoint_tests;

#[cfg(test)]
#[path = "custom_integrations_response_tests.rs"]
mod response_tests;

#[cfg(test)]
#[path = "custom_integrations_scalar_bounds_tests.rs"]
mod scalar_bounds_tests;

#[cfg(test)]
#[path = "custom_integrations_http_error_tests.rs"]
mod http_error_tests;

#[cfg(test)]
#[path = "custom_integrations_catalog_documentation_tests.rs"]
mod catalog_documentation_tests;

#[cfg(test)]
#[path = "custom_integrations_catalog_size_tests.rs"]
mod catalog_size_tests;

#[cfg(test)]
#[path = "custom_integrations_builder_questions_tests.rs"]
mod builder_questions_tests;
