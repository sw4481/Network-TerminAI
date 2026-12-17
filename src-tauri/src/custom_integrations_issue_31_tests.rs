use super::*;
use crate::vault::InMemoryKeyringStore;
use axum::{
    http::{HeaderMap, Uri},
    Json, Router,
};

struct Fixture {
    runtime: Runtime,
    vault: Arc<VaultState>,
    db: Arc<Mutex<Connection>>,
    envelope: String,
    path: std::path::PathBuf,
    #[cfg_attr(
        windows,
        allow(dead_code, reason = "Keyring reused by Unix-only restart test")
    )]
    keyring: Arc<dyn crate::vault::KeyringStore>,
    _directory: tempfile::TempDir,
}

fn fixture() -> Fixture {
    fixture_with(Arc::new(InMemoryKeyringStore::new()))
}
fn fixture_with(keyring: Arc<dyn crate::vault::KeyringStore>) -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let db = Arc::new(Mutex::new(crate::db::open_and_migrate(&path).unwrap()));
    let vault = Arc::new(VaultState::new(keyring.clone(), Duration::from_secs(600)));
    let envelope = vault
        .store
        .create_envelope(
            &db.lock(),
            "Lifecycle31",
            None,
            Zeroizing::new(b"fixture-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Lifecycle31",
            Zeroizing::new(b"fixture-passphrase".to_vec()),
        )
        .unwrap();
    Fixture {
        runtime: Runtime::new(db.clone(), vault.clone()).unwrap(),
        vault,
        db,
        envelope: envelope.id,
        path,
        keyring,
        _directory: directory,
    }
}

async fn service() -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    let router = Router::new().fallback(move |uri: Uri, headers: HeaderMap| { let seen = seen.clone(); async move {
        seen.lock().push(json!({"target":uri.to_string(), "auth":headers.get("authorization").and_then(|h|h.to_str().ok()), "tenant":headers.get("x-tenant").and_then(|h|h.to_str().ok())}));
        Json(json!({"ok":true}))
    }});
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (origin, log, task)
}

fn definition(origin: &str) -> Value {
    json!({"name":"Lifecycle31", "servers":[origin], "auth":{"type":"basic"}, "fields":[], "test_operation":"health", "operations":[
        {"id":"health","method":"GET","path":"/health","read_only":true},
        {"id":"change","method":"POST","path":"/things","read_only":false}
    ]})
}
fn config(f: &Fixture) -> Value {
    json!({"vault_envelope_id":f.envelope,"reviewed_reads":["health"]})
}
async fn installed(f: &Fixture, origin: &str) -> String {
    let id = f.runtime.save(None, definition(origin)).unwrap().id;
    f.runtime
        .configure(
            &id,
            config(f),
            json!({"username":"active-user","password":"active-password"}),
        )
        .unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    id
}

#[tokio::test]
async fn draft_configuration_preserves_working_connection_and_pending_active_approval() {
    let f = fixture();
    let (a, seen_a, server_a) = service().await;
    let (b, seen_b, server_b) = service().await;
    let id = installed(&f, &a).await;
    f.runtime.set_availability(&id, true, Some(true)).unwrap();
    let binding = f.runtime.bind(&id).unwrap();
    let architect = f
        .runtime
        .bind_architect(&id, Arc::new(AtomicBool::new(false)))
        .unwrap();
    f.runtime.save(Some(id.clone()), definition(&b)).unwrap();
    let candidate = f
        .runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"draft-user","password":"draft-password"}),
        )
        .unwrap();
    assert!(
        candidate.enabled && candidate.architect_enabled,
        "draft configuration must not disable active authority"
    );
    f.runtime.read(&binding, "health", json!({})).await.unwrap();
    f.runtime
        .read(&architect, "health", json!({}))
        .await
        .unwrap();
    assert!(
        seen_b.lock().is_empty(),
        "active reads must not target the draft destination"
    );
    let editor = f.runtime.clone();
    let edit_id = id.clone();
    let values = config(&f);
    f.runtime
        .request_change(
            &binding,
            "change",
            json!({}),
            Duration::from_secs(30),
            move |_| async move {
                editor.configure(&edit_id, values, json!({})).unwrap();
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert_eq!(seen_a.lock().len(), 4);
    assert!(seen_a
        .lock()
        .iter()
        .all(|r| r["auth"] == format!("Basic {}", STANDARD.encode("active-user:active-password"))));
    assert_eq!(
        f.vault
            .store
            .list_secrets(&f.db.lock(), &f.envelope)
            .unwrap()
            .len(),
        2,
        "active and candidate ciphertext must both survive"
    );
    server_a.abort();
    server_b.abort();
}

#[tokio::test]
async fn public_revision_review_and_fresh_test_receipt_preserve_active_context() {
    let f = fixture();
    let (a, _seen_a, server_a) = service().await;
    let (b, _seen_b, server_b) = service().await;
    let id = installed(&f, &a).await;
    let mut candidate = definition(&b);
    candidate["operations"][1] =
        json!({"id":"change","method":"GET","path":"/new-authority","read_only":true});
    let saved = f.runtime.save(Some(id.clone()), candidate).unwrap();
    let public = serde_json::to_value(saved).unwrap();
    assert_eq!(
        public["active_revision"], 1,
        "reopening must identify the working active revision separately from the candidate"
    );
    assert_eq!(public["active_values"]["reviewed_reads"], json!(["health"]));
    assert_eq!(public["active_tested"], true);
    let mut values = config(&f);
    values["reviewed_reads"] = json!(["health", "change"]);
    let configured = f
        .runtime
        .configure(
            &id,
            values,
            json!({"username":"revised-user","password":"revised-password"}),
        )
        .unwrap();
    let public = serde_json::to_value(configured).unwrap();
    for category in [
        "operations",
        "destinations",
        "auth",
        "settings",
        "side_effects",
        "new_authority",
    ] {
        assert!(
            !public["replacement_review"][category].is_null(),
            "missing native review category {category}"
        );
    }
    assert!(public["replacement_review"]["new_authority"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["operation_id"] == "change"));
    f.runtime.test_connection(&id).await.unwrap();
    let public = serde_json::to_value(f.runtime.list().unwrap().remove(0)).unwrap();
    assert!(
        public["test_receipt"]
            .as_str()
            .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok()),
        "a successful exact test must expose a native receipt, not only a mutable tested boolean"
    );
    let text = public.to_string();
    assert!(!text.contains("active-password") && !text.contains("revised-password"));
    for metadata in f
        .vault
        .store
        .list_secrets(&f.db.lock(), &f.envelope)
        .unwrap()
    {
        assert!(
            !text.contains(&metadata.id),
            "public context must not reveal native credential references"
        );
    }
    server_a.abort();
    server_b.abort();
}

#[tokio::test]
async fn compatible_added_operations_preserve_untouched_credentials_and_nonsecret_settings() {
    let f = fixture();
    let (origin, seen, server) = service().await;
    let document = json!({"openapi":"3.0.3","info":{"title":"Compatible lifecycle","version":"1"},"servers":[{"url":origin}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],"paths":{
        "/health":{"get":{"operationId":"health","parameters":[{"in":"header","name":"X-Tenant","required":true,"schema":{"type":"string","default":"blue","enum":["blue","green"]}}]}}
    }});
    let fields = json!([{"key":"header:X-Tenant","source_id":"header:X-Tenant","label":"X-Tenant","location":"header","name":"X-Tenant","type":"string","required":true,"secret":false,"schema":{"type":"string","default":"blue","enum":["blue","green"]},"default":"blue","enum":["blue","green"],"operation_ids":["health"]}]);
    let mut draft = import_openapi(&document.to_string()).unwrap();
    draft["fields"] = fields.clone();
    draft["operations"][0]["read_only"] = json!(true);
    draft["test_operation"] = json!("health");
    let id = f.runtime.save(None, draft).unwrap().id;
    let mut values = config(&f);
    values["settings"] = json!({"header:X-Tenant":"green"});
    f.runtime
        .configure(
            &id,
            values,
            json!({"username":"compatible-user","password":"compatible-password"}),
        )
        .unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    let original_secret = f
        .vault
        .store
        .list_secrets(&f.db.lock(), &f.envelope)
        .unwrap()
        .remove(0)
        .id;
    let mut replacement = document;
    replacement["paths"]["/more"] = json!({"get":{"operationId":"more"}});
    let mut draft = import_openapi(&replacement.to_string()).unwrap();
    draft["fields"] = fields;
    for op in draft["operations"].as_array_mut().unwrap() {
        op["read_only"] = json!(true);
    }
    draft["test_operation"] = json!("health");
    let saved = f.runtime.save(Some(id.clone()), draft).unwrap();
    assert_eq!(
        saved.authentication["requires_reentry"], false,
        "a new operation in the same existing auth realm must not demand new credentials"
    );
    let configured = f
        .runtime
        .configure(&id, json!({"reviewed_reads":["health","more"]}), json!({}))
        .unwrap();
    assert_eq!(
        configured.values["settings"]["header:X-Tenant"], "green",
        "omitted compatible settings must not revert to documented defaults"
    );
    assert_eq!(configured.values["vault_envelope_id"], f.envelope);
    let metadata = f
        .vault
        .store
        .list_secrets(&f.db.lock(), &f.envelope)
        .unwrap();
    assert_eq!(metadata.len(), 1);
    assert_eq!(
        metadata[0].id, original_secret,
        "untouched credentials should preserve their opaque reference/version"
    );
    let receipt = f.runtime.test_candidate(&id).await.unwrap();
    f.runtime
        .activate_checked(
            &id,
            receipt["revision"].as_u64().unwrap(),
            receipt["test_receipt"].as_str().unwrap(),
        )
        .unwrap();
    f.runtime
        .read(&f.runtime.bind(&id).unwrap(), "health", json!({}))
        .await
        .unwrap();
    assert!(seen.lock().iter().all(|r| r["tenant"] == "green"));
    server.abort();
}

#[tokio::test]
async fn same_revision_credential_replacement_is_explicit_and_direct_rotation_revokes_active() {
    let f = fixture();
    let (origin, seen, server) = service().await;
    let id = installed(&f, &origin).await;
    let original = f
        .vault
        .store
        .list_secrets(&f.db.lock(), &f.envelope)
        .unwrap()
        .remove(0)
        .id;
    let disabled = f.runtime.set_enabled(&id, false).unwrap();
    assert_eq!(
        serde_json::to_value(disabled).unwrap()["has_pending_replacement"],
        false,
        "disabling an unchanged installed version must not invent a replacement"
    );
    let candidate = f
        .runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"replacement-user","password":"replacement-password"}),
        )
        .unwrap();
    assert_eq!(candidate.revision, 1);
    let public = serde_json::to_value(candidate).unwrap();
    assert_eq!(public["active_revision"], 1);
    assert_eq!(public["has_pending_replacement"], true);
    assert_eq!(
        public["replacement_review"]["auth"]["credentials_changed"],
        true
    );
    assert_eq!(public["active_tested"], true);
    let first = f.runtime.test_candidate(&id).await.unwrap();
    let second = f.runtime.test_candidate(&id).await.unwrap();
    assert!(f
        .runtime
        .activate_checked(&id, 1, first["test_receipt"].as_str().unwrap())
        .is_err());
    let activated = f
        .runtime
        .activate_checked(&id, 1, second["test_receipt"].as_str().unwrap())
        .unwrap();
    assert!(
        !activated.enabled && !activated.architect_enabled,
        "replacement cannot silently undo explicit disablement/opt-out"
    );
    assert_eq!(
        serde_json::to_value(activated).unwrap()["has_pending_replacement"],
        false
    );
    assert!(
        f.runtime
            .activate_checked(&id, 1, second["test_receipt"].as_str().unwrap())
            .is_err(),
        "receipt is consumed by activation"
    );
    f.runtime.set_enabled(&id, true).unwrap();
    let active = f.runtime.bind(&id).unwrap();
    f.runtime.read(&active, "health", json!({})).await.unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert_eq!(
        seen.lock().last().unwrap()["auth"],
        format!(
            "Basic {}",
            STANDARD.encode("replacement-user:replacement-password")
        )
    );
    let metadata = f
        .vault
        .store
        .list_secrets(&f.db.lock(), &f.envelope)
        .unwrap();
    let current = metadata.iter().find(|m| m.id != original).unwrap();
    f.vault.store.rotate_secret(&f.db.lock(), &f.vault.lock, &current.id, Zeroizing::new(br#"{"schemes":{"basic":{"username":"rotated-user","password":"rotated-password"}}}"#.to_vec())).unwrap();
    let before = seen.lock().len();
    assert!(f.runtime.read(&active, "health", json!({})).await.is_err());
    assert_eq!(seen.lock().len(), before);
    let public = serde_json::to_value(f.runtime.list().unwrap().remove(0)).unwrap();
    assert_eq!(public["has_pending_replacement"], true);
    assert_eq!(public["active_tested"], false);
    assert!(f
        .runtime
        .activate_checked(&id, 1, second["test_receipt"].as_str().unwrap())
        .is_err());
    let fresh = f.runtime.test_candidate(&id).await.unwrap();
    f.runtime
        .activate_checked(&id, 1, fresh["test_receipt"].as_str().unwrap())
        .unwrap();
    f.runtime
        .read(&f.runtime.bind(&id).unwrap(), "health", json!({}))
        .await
        .unwrap();
    assert_eq!(
        seen.lock().last().unwrap()["auth"],
        format!("Basic {}", STANDARD.encode("rotated-user:rotated-password"))
    );
    server.abort();
}

// Historical serializer output is fixture INPUT only. Assertions use public
// Runtime responses/dispatch, never private state or direct database assertions.
fn historical_row_input(f: &Fixture, id: &str) {
    let text: String =
        f.db.lock()
            .query_row(
                "SELECT state_json FROM custom_integrations WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
    let mut row: Value = serde_json::from_str(&text).unwrap();
    row.as_object_mut().unwrap().remove("active_connection");
    row.as_object_mut().unwrap().remove("test_receipt");
    for key in ["tested", "active_stamp"] {
        if let Some(stamp) = row[key].as_object_mut() {
            stamp.remove("secret_id");
        }
    }
    if let Some(context) = row["credential_context"].as_str() {
        let mut context: Value = serde_json::from_str(context).unwrap();
        context.as_object_mut().unwrap().remove("bindings");
        row["credential_context"] = json!(context.to_string());
    }
    f.db.lock()
        .execute(
            "UPDATE custom_integrations SET state_json=?2 WHERE id=?1",
            params![id, row.to_string()],
        )
        .unwrap();
}

#[tokio::test]
async fn historical_rows_recover_only_demonstrably_matching_active_connections() {
    let (a, seen_a, server_a) = service().await;
    let (b, seen_b, server_b) = service().await;
    let matching = fixture();
    let id = installed(&matching, &a).await;
    historical_row_input(&matching, &id);
    matching
        .runtime
        .read(&matching.runtime.bind(&id).unwrap(), "health", json!({}))
        .await
        .unwrap();
    let ambiguous = fixture();
    let id = installed(&ambiguous, &a).await;
    ambiguous
        .runtime
        .save(Some(id.clone()), definition(&b))
        .unwrap();
    ambiguous
        .runtime
        .configure(
            &id,
            config(&ambiguous),
            json!({"username":"candidate-user","password":"candidate-password"}),
        )
        .unwrap();
    ambiguous.runtime.set_enabled(&id, false).unwrap();
    historical_row_input(&ambiguous, &id);
    let public = serde_json::to_value(ambiguous.runtime.list().unwrap().remove(0)).unwrap();
    assert!(
        public["active_values"].is_null(),
        "legacy candidate values must not be misrepresented as the installed snapshot"
    );
    assert_eq!(public["active_tested"], false);
    assert_eq!(public["enabled"], false);
    assert!(public["active_recovery"]
        .as_str()
        .is_some_and(|s| s.contains("test")));
    assert!(ambiguous.runtime.bind(&id).is_err());
    assert!(ambiguous.runtime.set_enabled(&id, true).is_err());
    assert!(seen_b.lock().is_empty());
    let receipt = ambiguous.runtime.test_candidate(&id).await.unwrap();
    ambiguous
        .runtime
        .activate_checked(
            &id,
            receipt["revision"].as_u64().unwrap(),
            receipt["test_receipt"].as_str().unwrap(),
        )
        .unwrap();
    assert!(!ambiguous.runtime.list().unwrap()[0].enabled);
    ambiguous.runtime.set_enabled(&id, true).unwrap();
    ambiguous
        .runtime
        .read(&ambiguous.runtime.bind(&id).unwrap(), "health", json!({}))
        .await
        .unwrap();
    assert_eq!(seen_b.lock().len(), 2);
    assert_eq!(seen_a.lock().len(), 3);
    server_a.abort();
    server_b.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_and_obsolete_tests_cannot_leave_or_restore_an_activation_receipt() {
    use axum::http::StatusCode;
    let f = fixture();
    let (origin, active_seen, server) = service().await;
    let id = installed(&f, &origin).await;
    let active = f.runtime.bind(&id).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let candidate_origin = format!("http://{}", listener.local_addr().unwrap());
    let fail = Arc::new(AtomicBool::new(false));
    let hold = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let (bad, block, reached, resume) =
        (fail.clone(), hold.clone(), entered.clone(), release.clone());
    let router = Router::new().fallback(move || {
        let (bad, block, reached, resume) =
            (bad.clone(), block.clone(), reached.clone(), resume.clone());
        async move {
            let failure = bad.load(Ordering::Acquire);
            if block.swap(false, Ordering::AcqRel) {
                reached.notify_one();
                resume.notified().await;
            }
            (
                if failure {
                    StatusCode::BAD_REQUEST
                } else {
                    StatusCode::OK
                },
                Json(json!({"ok":!failure})),
            )
        }
    });
    let candidate_server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    f.runtime
        .save(Some(id.clone()), definition(&candidate_origin))
        .unwrap();
    f.runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"candidate-user","password":"candidate-password"}),
        )
        .unwrap();
    let good = f.runtime.test_candidate(&id).await.unwrap();
    fail.store(true, Ordering::Release);
    assert!(f.runtime.test_candidate(&id).await.is_err());
    let record = f.runtime.list().unwrap().remove(0);
    assert!(!record.tested && record.test_receipt.is_none(), "a failed fresh test must revoke the earlier candidate receipt, not leave activation authorized");
    assert!(f
        .runtime
        .activate_checked(&id, record.revision, good["test_receipt"].as_str().unwrap())
        .is_err());
    fail.store(false, Ordering::Release);
    hold.store(true, Ordering::Release);
    let (tester, test_id) = (f.runtime.clone(), id.clone());
    let old = tokio::spawn(async move { tester.test_candidate(&test_id).await });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    fail.store(true, Ordering::Release);
    assert!(f.runtime.test_candidate(&id).await.is_err());
    release.notify_one();
    assert!(old.await.unwrap().is_err(), "an obsolete successful completion cannot restore a receipt after a newer failed test of the same revision/configuration");
    assert!(!f.runtime.list().unwrap()[0].tested);
    f.runtime.read(&active, "health", json!({})).await.unwrap();
    assert_eq!(active_seen.lock().len(), 2);
    server.abort();
    candidate_server.abort();
}

#[derive(Default)]
struct DeletionFault {
    inner: InMemoryKeyringStore,
    fail: AtomicBool,
}
impl crate::vault::KeyringStore for DeletionFault {
    fn set(&self, key: &str, value: &[u8]) -> Result<(), crate::vault::VaultError> {
        self.inner.set(key, value)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, crate::vault::VaultError> {
        self.inner.get(key)
    }
    fn delete(&self, key: &str) -> Result<(), crate::vault::VaultError> {
        if self.fail.load(Ordering::Acquire) {
            Err(crate::vault::VaultError::Keyring(
                "fixture deletion unavailable".into(),
            ))
        } else {
            self.inner.delete(key)
        }
    }
}

#[tokio::test]
async fn committed_replacement_and_revocation_report_cleanup_failure_and_retry_residual_ciphertext()
{
    let keyring = Arc::new(DeletionFault::default());
    let f = fixture_with(keyring.clone());
    let (origin, seen, server) = service().await;
    let id = installed(&f, &origin).await;
    let old = f.runtime.bind(&id).unwrap();
    f.runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"new-user","password":"new-password"}),
        )
        .unwrap();
    let receipt = f.runtime.test_candidate(&id).await.unwrap();
    keyring.fail.store(true, Ordering::Release);
    let error = f
        .runtime
        .activate_checked(
            &id,
            receipt["revision"].as_u64().unwrap(),
            receipt["test_receipt"].as_str().unwrap(),
        )
        .unwrap_err();
    assert!(
        error.contains("activated") && error.contains("cleanup"),
        "a post-commit cleanup failure must not pretend activation rolled back: {error}"
    );
    assert!(f.runtime.read(&old, "health", json!({})).await.is_err());
    let active = f.runtime.bind(&id).unwrap();
    f.runtime.read(&active, "health", json!({})).await.unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert_eq!(
        seen.lock().last().unwrap()["auth"],
        format!("Basic {}", STANDARD.encode("new-user:new-password"))
    );
    assert_eq!(
        f.vault
            .store
            .list_secrets(&f.db.lock(), &f.envelope)
            .unwrap()
            .len(),
        2,
        "failed keyring deletion must retain metadata for a truthful retry"
    );
    keyring.fail.store(false, Ordering::Release);
    f.runtime.configure(&id, config(&f), json!({})).unwrap();
    assert_eq!(
        f.vault
            .store
            .list_secrets(&f.db.lock(), &f.envelope)
            .unwrap()
            .len(),
        1
    );
    f.runtime.read(&active, "health", json!({})).await.unwrap();
    keyring.fail.store(true, Ordering::Release);
    let error = f.runtime.clear_credentials(&id).unwrap_err();
    assert!(error.contains("revoked") && error.contains("cleanup"));
    assert!(f.runtime.bind(&id).is_err());
    assert_eq!(
        f.vault
            .store
            .list_secrets(&f.db.lock(), &f.envelope)
            .unwrap()
            .len(),
        1
    );
    keyring.fail.store(false, Ordering::Release);
    f.runtime.clear_credentials(&id).unwrap();
    assert!(f
        .vault
        .store
        .list_secrets(&f.db.lock(), &f.envelope)
        .unwrap()
        .is_empty());
    server.abort();
}

#[tokio::test]
async fn new_auth_requirements_preserve_only_compatible_per_scheme_recipients() {
    let f = fixture();
    let (a, seen_a, server_a) = service().await;
    let (b, seen_b, server_b) = service().await;
    let (c, seen_c, server_c) = service().await;
    let mut doc = json!({"openapi":"3.0.3","info":{"title":"Independent auth realms","version":"1"},"servers":[{"url":a}],"components":{"securitySchemes":{"left":{"type":"http","scheme":"basic"},"right":{"type":"http","scheme":"basic"}}},"security":[{"left":[]}],"paths":{
        "/health":{"get":{"operationId":"health"}},"/other":{"get":{"operationId":"other","servers":[{"url":b}],"security":[{"right":[]}]}}
    }});
    let prepare = |doc: &Value| {
        let mut draft = import_openapi(&doc.to_string()).unwrap();
        for op in draft["operations"].as_array_mut().unwrap() {
            op["read_only"] = json!(true);
        }
        draft["test_operation"] = json!("health");
        draft
    };
    let id = f.runtime.save(None, prepare(&doc)).unwrap().id;
    let mut values = config(&f);
    values["reviewed_reads"] = json!(["health", "other"]);
    f.runtime.configure(&id, values, json!({"schemes":{"left":{"username":"left-user","password":"left-password"},"right":{"username":"right-user","password":"right-password"}}})).unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    let old = f.runtime.bind(&id).unwrap();
    doc["components"]["securitySchemes"]["third"] = json!({"type":"http","scheme":"bearer"});
    doc["paths"]["/third"] =
        json!({"get":{"operationId":"third","servers":[{"url":c}],"security":[{"third":[]}]}});
    f.runtime.save(Some(id.clone()), prepare(&doc)).unwrap();
    let mut values = config(&f);
    values["reviewed_reads"] = json!(["health", "other", "third"]);
    f.runtime.configure(&id, values.clone(), json!({"schemes":{"third":{"token":"third-token"}}})).expect("adding a new auth requirement must preserve untouched compatible existing realms rather than erase every credential");
    f.runtime.read(&old, "other", json!({})).await.unwrap();
    let receipt = f.runtime.test_candidate(&id).await.unwrap();
    f.runtime
        .activate_checked(
            &id,
            receipt["revision"].as_u64().unwrap(),
            receipt["test_receipt"].as_str().unwrap(),
        )
        .unwrap();
    let active = f.runtime.bind(&id).unwrap();
    for op in ["health", "other", "third"] {
        f.runtime.read(&active, op, json!({})).await.unwrap();
    }
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert!(seen_a
        .lock()
        .iter()
        .all(|v| v["auth"] == format!("Basic {}", STANDARD.encode("left-user:left-password"))));
    assert!(seen_b
        .lock()
        .iter()
        .all(|v| v["auth"] == format!("Basic {}", STANDARD.encode("right-user:right-password"))));
    assert_eq!(seen_c.lock().last().unwrap()["auth"], "Bearer third-token");
    assert_eq!(
        f.vault
            .store
            .list_secrets(&f.db.lock(), &f.envelope)
            .unwrap()
            .len(),
        1
    );
    // A selected existing scheme acquiring another recipient must NOT inherit
    // that scheme's old credential, even though other schemes remain compatible.
    doc["paths"]["/health"]["get"]["servers"] = json!([{"url":c}]);
    f.runtime.save(Some(id.clone()), prepare(&doc)).unwrap();
    let before = seen_c.lock().len();
    assert!(f.runtime.configure(&id, values, json!({})).is_err());
    assert!(f.runtime.test_candidate(&id).await.is_err());
    assert_eq!(seen_c.lock().len(), before);
    f.runtime.read(&active, "health", json!({})).await.unwrap();
    server_a.abort();
    server_b.abort();
    server_c.abort();
}

fn competing_activation(
    left: Runtime,
    right: Runtime,
    id: &str,
    revision: u64,
    receipt: &str,
) -> usize {
    let barrier = Arc::new(std::sync::Barrier::new(2));
    std::thread::scope(|scope| {
        let ready = barrier.clone();
        let a = scope.spawn(move || {
            ready.wait();
            left.activate_checked(id, revision, receipt)
        });
        let b = scope.spawn(move || {
            barrier.wait();
            right.activate_checked(id, revision, receipt)
        });
        [a.join().unwrap(), b.join().unwrap()]
            .into_iter()
            .filter(Result::is_ok)
            .count()
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn independent_clients_cannot_activate_stale_initial_or_replacement_revisions() {
    let f = fixture();
    let (a, seen_a, server_a) = service().await;
    let (b, seen_b, server_b) = service().await;
    let id = f.runtime.save(None, definition(&a)).unwrap().id;
    f.runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"a-user","password":"a-password"}),
        )
        .unwrap();
    let initial_a = f.runtime.test_candidate(&id).await.unwrap();
    let peer = Runtime::new(
        Arc::new(Mutex::new(crate::db::open_and_migrate(&f.path).unwrap())),
        f.vault.clone(),
    )
    .unwrap();
    peer.save(Some(id.clone()), definition(&b)).unwrap();
    peer.configure(
        &id,
        config(&f),
        json!({"username":"b-user","password":"b-password"}),
    )
    .unwrap();
    let initial_b = peer.test_candidate(&id).await.unwrap();
    assert!(
        f.runtime
            .activate_checked(
                &id,
                initial_a["revision"].as_u64().unwrap(),
                initial_a["test_receipt"].as_str().unwrap()
            )
            .is_err(),
        "stale initial installer A cannot silently activate B"
    );
    assert!(f.runtime.agents().unwrap().is_empty());
    assert_eq!(
        competing_activation(
            f.runtime.clone(),
            peer.clone(),
            &id,
            initial_b["revision"].as_u64().unwrap(),
            initial_b["test_receipt"].as_str().unwrap()
        ),
        1,
        "only one competing database actor can consume the initial receipt"
    );
    let old = f.runtime.bind(&id).unwrap();
    f.runtime.read(&old, "health", json!({})).await.unwrap();
    f.runtime.save(Some(id.clone()), definition(&a)).unwrap();
    f.runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"a-user","password":"a-password"}),
        )
        .unwrap();
    let replacement = f.runtime.test_candidate(&id).await.unwrap();
    assert!(peer
        .activate_checked(
            &id,
            initial_b["revision"].as_u64().unwrap(),
            initial_b["test_receipt"].as_str().unwrap()
        )
        .is_err());
    let (left, right, replace_id) = (f.runtime.clone(), peer.clone(), id.clone());
    let before_b = seen_b.lock().len();
    assert!(
        f.runtime
            .request_change(
                &old,
                "change",
                json!({}),
                Duration::from_secs(30),
                move |_| async move {
                    assert_eq!(
                        competing_activation(
                            left,
                            right,
                            &replace_id,
                            replacement["revision"].as_u64().unwrap(),
                            replacement["test_receipt"].as_str().unwrap()
                        ),
                        1,
                        "replacement has exactly one atomic winner too"
                    );
                    Ok(ApprovalDecision::Run(Value::Null))
                }
            )
            .await
            .is_err(),
        "a pending approval for the replaced active snapshot must not dispatch"
    );
    assert_eq!(seen_b.lock().len(), before_b);
    let current = peer.bind(&id).unwrap();
    peer.read(&current, "health", json!({})).await.unwrap();
    assert_eq!(peer.descriptor(&current).unwrap()["revision"], 3);
    assert_eq!(seen_a.lock().len(), 3);
    server_a.abort();
    server_b.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires the existing synced Python sidecar; run with --include-ignored"]
async fn real_builder_edit_failure_cancel_and_database_restart_keep_working_active_context() {
    let f = fixture();
    let (origin, seen, server) = service().await;
    let id = f.runtime.save(None, definition(&origin)).unwrap().id;
    f.runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"native-user","password":"native-only-secret-reference"}),
        )
        .unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    f.runtime.set_availability(&id, true, Some(true)).unwrap();
    let old = f.runtime.bind(&id).unwrap();
    let mut state = crate::commands::AppState::new(
        crate::db::open_and_migrate(&f.path).unwrap(),
        f.path.clone(),
    );
    state.db = f.db.clone();
    state.vault = f.vault.clone();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let observation = f._directory.path().join("model-observations.jsonl");
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        root.join("sidecar/.venv/bin/python")
            .to_string_lossy()
            .into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_27_sidecar.py")
                .to_string_lossy()
                .into_owned(),
            "--builder-observation-file".into(),
            observation.to_string_lossy().into_owned(),
        ],
    ));
    let state = Arc::new(state);
    let doc = json!({"name":"revision.json","text":json!({"openapi":"3.0.3","info":{"title":"Revised complete catalog","version":"1"},"servers":[{"url":origin}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],"paths":{"/health":{"get":{"operationId":"health"}},"/things":{"post":{"operationId":"change"}}}}).to_string()});
    for (message, expected) in [
        ("__questions_builder__", "completed"),
        ("__fail_builder__", "failed"),
    ] {
        let result = builder::build(
            &state,
            Some(id.clone()),
            None,
            message.into(),
            vec![doc.clone()],
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(
            result["status"], expected,
            "public Builder response: {result}"
        );
        assert_eq!(result["record"]["active_revision"], 1);
        assert_eq!(result["record"]["enabled"], true);
        f.runtime.read(&old, "health", json!({})).await.unwrap();
        assert!(!result.to_string().contains("native-only-secret-reference"));
    }
    let job = uuid::Uuid::new_v4().to_string();
    let (worker, run_id, run_job) = (state.clone(), id.clone(), job.clone());
    let pending = tokio::spawn(async move {
        builder::build(
            &worker,
            Some(run_id),
            Some(run_job),
            "__slow_builder__".into(),
            vec![],
            vec![],
        )
        .await
    });
    let pid = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&observation) {
                if let Some(receipt) = text
                    .lines()
                    .filter_map(|s| serde_json::from_str::<Value>(s).ok())
                    .find(|v| v["mode"] == "__slow_builder__")
                {
                    break receipt["pid"].as_i64().unwrap() as i32;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("real configured model must enter its private blocking subprocess");
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    f.runtime.read(&old, "health", json!({})).await.unwrap();
    builder::status(&state, &job, true).unwrap();
    tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let cancelled = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let result = builder::status(&state, &job, false).unwrap();
            if result["status"] != "cleanup_pending" {
                break result;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    assert_ne!(
        unsafe { libc::kill(pid, 0) },
        0,
        "cancel must actually reap the model subprocess"
    );
    let saved = f.runtime.list().unwrap().remove(0);
    let messages = saved.builder.as_ref().unwrap()["messages"].clone();
    let turns = messages.as_array().unwrap();
    assert_eq!(
        turns
            .iter()
            .filter(|turn| turn["role"] == "user")
            .map(|turn| turn["content"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec![
            "__questions_builder__",
            "__fail_builder__",
            "__slow_builder__"
        ],
        "actual edit/failure/cancel user turns must persist once, in order"
    );
    assert_eq!(
        turns
            .iter()
            .filter(|turn| turn["role"] == "assistant")
            .count(),
        1,
        "only the successful provider turn has an assistant completion"
    );
    assert!(turns.iter().any(|turn| turn["role"] == "assistant"
        && turn["content"]
            .as_str()
            .is_some_and(|text| text.contains("No execution is available"))));
    let restarted_vault = Arc::new(VaultState::new(f.keyring.clone(), Duration::from_secs(600)));
    let restarted_db = Arc::new(Mutex::new(crate::db::open_and_migrate(&f.path).unwrap()));
    let restarted = Runtime::new(restarted_db.clone(), restarted_vault.clone()).unwrap();
    let restored = restarted.list().unwrap().remove(0);
    assert_eq!(restored.builder.as_ref().unwrap()["messages"], messages);
    assert_eq!(restored.draft, saved.draft);
    assert_eq!(restored.active, saved.active);
    assert_eq!(restored.active_values, saved.active_values);
    assert!(restored.enabled && restored.architect_enabled);
    assert!(
        !restored.tested && restarted.bind(&id).is_err(),
        "restart must not restore an unlocked vault/test capability"
    );
    restarted_vault
        .store
        .unlock_envelope(
            &restarted_db.lock(),
            &restarted_vault.lock,
            "Lifecycle31",
            Zeroizing::new(b"fixture-passphrase".to_vec()),
        )
        .unwrap();
    assert!(restarted.read(&old, "health", json!({})).await.is_err());
    assert!(restarted
        .request_change(
            &old,
            "change",
            json!({}),
            Duration::from_secs(30),
            |_| async { panic!("old approval capability cannot reopen after restart") }
        )
        .await
        .is_err());
    let current = restarted.bind(&id).unwrap();
    restarted.read(&current, "health", json!({})).await.unwrap();
    restarted.set_availability(&id, false, Some(false)).unwrap();
    assert!(restarted.read(&current, "health", json!({})).await.is_err());
    let again = Runtime::new(
        Arc::new(Mutex::new(crate::db::open_and_migrate(&f.path).unwrap())),
        restarted_vault,
    )
    .unwrap();
    assert!(!again.list().unwrap()[0].enabled && !again.list().unwrap()[0].architect_enabled);
    again.set_enabled(&id, true).unwrap();
    assert!(again
        .bind_architect(&id, Arc::new(AtomicBool::new(false)))
        .is_err());
    again
        .read(&again.bind(&id).unwrap(), "health", json!({}))
        .await
        .unwrap();
    assert_eq!(seen.lock().len(), 6);
    state.agent.stop();
    server.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the existing synced Python sidecar; run with --include-ignored"]
async fn actual_graph_process_loss_revokes_pending_native_approval_without_http() {
    let f = fixture();
    let (origin, seen, server) = service().await;
    let mut draft = definition(&origin);
    draft["operations"][1] = json!({"id":"create","method":"POST","path":"/things","read_only":false,"request_body":{"content":{"application/json":{"schema":{"type":"object"}}}}});
    let id = f.runtime.save(None, draft).unwrap().id;
    f.runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"native-user","password":"native-password"}),
        )
        .unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    let mut state = crate::commands::AppState::new(
        crate::db::open_and_migrate(&f.path).unwrap(),
        f.path.clone(),
    );
    state.db = f.db.clone();
    state.vault = f.vault.clone();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        root.join("sidecar/.venv/bin/python")
            .to_string_lossy()
            .into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_23_sidecar.py")
                .to_string_lossy()
                .into_owned(),
        ],
    ));
    let state = Arc::new(state);
    let key = Arc::new(Mutex::new(None::<String>));
    let (saved, app) = (key.clone(), state.clone());
    let channel = tauri::ipc::Channel::new(move |body| {
        let tauri::ipc::InvokeResponseBody::Json(text) = body else {
            panic!("expected JSON event")
        };
        let event: Value = serde_json::from_str(&text).unwrap();
        if event["type"] == "custom_integration_approval_request" {
            let request = event["request"]["request_id"].as_str().unwrap().to_owned();
            *saved.lock() = Some(request.clone());
            app.agent.stop();
            let _ = crate::commands::custom_integrations::resolve_change(&app, &request, true);
        }
        Ok(())
    });
    let _ = tokio::time::timeout(
        Duration::from_secs(30),
        crate::commands::custom_integrations::run(
            &state,
            &id,
            "process-loss".into(),
            vec![],
            &uuid::Uuid::new_v4().to_string(),
            None,
            false,
            channel,
        ),
    )
    .await
    .unwrap();
    let request = key
        .lock()
        .clone()
        .expect("the actual graph must reach native approval before its process is stopped");
    assert!(crate::commands::custom_integrations::resolve_change(&state, &request, true).is_err());
    assert_eq!(seen.lock().len(),1,"only the explicit safe test may reach HTTP; process loss must revoke the approved proposal");
    server.abort();
}

#[tokio::test]
async fn draft_tls_changes_preserve_the_installed_trust_and_credential_snapshot() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign];
    // Distinct issuer/subject names keep OpenSSL from treating the leaf as self-signed.
    ca_params.distinguished_name.push(
        rcgen::DnType::CommonName,
        "TerminAI synthetic fixture root CA",
    );
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let params = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap();
    let key = rcgen::KeyPair::generate().unwrap();
    let certificate = params.signed_by(&key, &ca, &ca_key).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (cert_path, key_path) = (
        directory.path().join("server.pem"),
        directory.path().join("server-key.pem"),
    );
    std::fs::write(&cert_path, format!("{}{}", certificate.pem(), ca.pem())).unwrap();
    std::fs::write(&key_path, key.serialize_pem()).unwrap();
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert_path, key_path)
        .await
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let observed = seen.clone();
    let router = Router::new().fallback(move |headers: HeaderMap| {
        let observed = observed.clone();
        async move {
            observed.lock().push(
                headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_owned(),
            );
            Json(json!({"ok":true}))
        }
    });
    let server = tokio::spawn(async move {
        axum_server::from_tcp_rustls(listener, tls)
            .serve(router.into_make_service())
            .await
            .unwrap();
    });
    let f = fixture();
    let id = f.runtime.save(None, definition(&origin)).unwrap().id;
    let mut trusted = config(&f);
    trusted["tls"] = json!([{"origin":origin,"ca_pem":ca.pem()}]);
    f.runtime
        .configure(
            &id,
            trusted,
            json!({"username":"trusted-user","password":"trusted-password"}),
        )
        .unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    let active = f.runtime.bind(&id).unwrap();
    let mut clear = config(&f);
    clear["tls"] = json!([{"origin":origin,"clear":true}]);
    f.runtime.configure(&id, clear, json!({})).unwrap();
    assert!(
        f.runtime.test_candidate(&id).await.is_err(),
        "candidate must not inherit trust explicitly cleared from its own settings"
    );
    f.runtime.read(&active, "health", json!({})).await.unwrap();
    assert_eq!(seen.lock().len(),2,"failed candidate TLS test must never dispatch, while the installed trust snapshot still does");
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert!(seen
        .lock()
        .iter()
        .all(|h| h == &format!("Basic {}", STANDARD.encode("trusted-user:trusted-password"))));
    f.vault.lock.lock(&f.envelope);
    assert!(f.runtime.read(&active, "health", json!({})).await.is_err());
    assert_eq!(
        seen.lock().len(),
        2,
        "real vault locking must still revoke the installed read authority"
    );
    server.abort();
}

#[tokio::test]
async fn draft_oauth_configuration_cannot_remove_the_installed_token_origin_protection() {
    let f = fixture();
    let (api, seen_api, api_server) = service().await;
    let (candidate_token, seen_candidate, candidate_server) = service().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let installed_token = format!("http://{}", listener.local_addr().unwrap());
    let tokens = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = tokens.clone();
    let router = Router::new().fallback(move || {
        let observed = observed.clone();
        async move {
            observed.fetch_add(1, Ordering::AcqRel);
            Json(
                json!({"access_token":"native-access-token","token_type":"Bearer","expires_in":60}),
            )
        }
    });
    let token_server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let make_definition = |token: &str| {
        let mut draft = import_openapi(&json!({"openapi":"3.0.3","info":{"title":"OAuth lifecycle","version":"1"},"servers":[{"url":api}],"components":{"securitySchemes":{"login":{"type":"oauth2","flows":{"clientCredentials":{"tokenUrl":format!("{token}/token"),"scopes":{}}}}}},"security":[{"login":[]}],"paths":{"/health":{"get":{"operationId":"health"}}}}).to_string()).unwrap();
        draft["operations"][0]["read_only"] = json!(true);
        draft["test_operation"] = json!("health");
        draft
    };
    let values = |token: &str| {
        let mut values = config(&f);
        values["auth"] = json!({"oauth":{"login":{"token_url":format!("{token}/token"),"client_auth":"basic","scopes":[],"reviewed":true}}});
        values
    };
    let id = f
        .runtime
        .save(None, make_definition(&installed_token))
        .unwrap()
        .id;
    f.runtime.configure(&id,values(&installed_token),json!({"schemes":{"login":{"client_id":"installed-client","client_secret":"installed-secret"}}})).unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    let active = f.runtime.bind(&id).unwrap();
    f.runtime
        .save(Some(id.clone()), make_definition(&candidate_token))
        .unwrap();
    f.runtime.configure(&id,values(&candidate_token),json!({"schemes":{"login":{"client_id":"candidate-client","client_secret":"candidate-secret"}}})).unwrap();
    let protected = f.runtime.protected_origins().unwrap();
    assert!(protected.contains(&installed_token),"a candidate OAuth endpoint must not remove the installed token destination from native transport protection");
    assert!(
        !protected.contains(&candidate_token),
        "an uninstalled candidate must not claim transport authority"
    );
    f.runtime.read(&active, "health", json!({})).await.unwrap();
    assert_eq!(tokens.load(Ordering::Acquire), 2);
    assert_eq!(seen_api.lock().len(), 2);
    assert!(seen_candidate.lock().is_empty());
    api_server.abort();
    candidate_server.abort();
    token_server.abort();
}

#[tokio::test]
async fn original_installed_realm_binds_legacy_flat_credentials_before_candidate_retention() {
    let f = fixture();
    let (a, seen_a, server_a) = service().await;
    let (b, seen_b, server_b) = service().await;
    let mut doc = json!({"openapi":"3.0.3","info":{"title":"Legacy credential ownership","version":"1"},"servers":[{"url":a}],"components":{"securitySchemes":{"left":{"type":"http","scheme":"basic"}}},"security":[{"left":[]}],"paths":{"/health":{"get":{"operationId":"health"}}}});
    let prepare = |doc: &Value| {
        let mut draft = import_openapi(&doc.to_string()).unwrap();
        for op in draft["operations"].as_array_mut().unwrap() {
            op["read_only"] = json!(true);
        }
        draft["test_operation"] = json!("health");
        draft
    };
    let id = f.runtime.save(None, prepare(&doc)).unwrap().id;
    f.runtime.configure(&id,config(&f),json!({"schemes":{"left":{"username":"legacy-left-user","password":"legacy-left-password"}}})).unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    let original = f
        .vault
        .store
        .list_secrets(&f.db.lock(), &f.envelope)
        .unwrap()
        .remove(0)
        .id;
    // Actual vault/public native APIs create the historical encrypted Basic
    // payload; serializer fixture INPUT removes only newer snapshot metadata.
    f.vault
        .store
        .rotate_secret(
            &f.db.lock(),
            &f.vault.lock,
            &original,
            Zeroizing::new(
                br#"{"username":"legacy-left-user","password":"legacy-left-password"}"#.to_vec(),
            ),
        )
        .unwrap();
    f.runtime.test_connection(&id).await.unwrap();
    f.runtime.activate(&id).unwrap();
    historical_row_input(&f, &id);
    let installed = f.runtime.bind(&id).unwrap();
    doc["components"]["securitySchemes"]["right"] = json!({"type":"http","scheme":"basic"});
    doc["paths"]["/right"] =
        json!({"get":{"operationId":"right","servers":[{"url":b}],"security":[{"right":[]}]}});
    f.runtime.save(Some(id.clone()), prepare(&doc)).unwrap();
    let mut values = config(&f);
    values["reviewed_reads"] = json!(["health", "right"]);
    f.runtime.configure(&id,values.clone(),json!({"schemes":{"right":{"username":"right-user","password":"right-password"}}})).expect("legacy flat credentials must be decoded against the known original installed left realm, not the new ambiguous draft");
    f.runtime
        .read(&installed, "health", json!({}))
        .await
        .unwrap();
    assert!(
        seen_b.lock().is_empty(),
        "preservation must never broadcast the old pair to the newly introduced realm"
    );
    let receipt = f.runtime.test_candidate(&id).await.unwrap();
    f.runtime
        .activate_checked(
            &id,
            receipt["revision"].as_u64().unwrap(),
            receipt["test_receipt"].as_str().unwrap(),
        )
        .unwrap();
    let active = f.runtime.bind(&id).unwrap();
    f.runtime.read(&active, "health", json!({})).await.unwrap();
    f.runtime.read(&active, "right", json!({})).await.unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert!(seen_a.lock().iter().all(|r| r["auth"]
        == format!(
            "Basic {}",
            STANDARD.encode("legacy-left-user:legacy-left-password")
        )));
    assert_eq!(
        seen_b.lock().last().unwrap()["auth"],
        format!("Basic {}", STANDARD.encode("right-user:right-password"))
    );
    let metadata = f
        .vault
        .store
        .list_secrets(&f.db.lock(), &f.envelope)
        .unwrap();
    assert_eq!(metadata.len(), 1);
    // When the ORIGINAL owner itself has two Basic realms, a flat pair is
    // genuinely ambiguous. No active-context shortcut may invent an owner.
    f.vault
        .store
        .rotate_secret(
            &f.db.lock(),
            &f.vault.lock,
            &metadata[0].id,
            Zeroizing::new(
                br#"{"username":"ambiguous-user","password":"ambiguous-password"}"#.to_vec(),
            ),
        )
        .unwrap();
    let before = (seen_a.lock().len(), seen_b.lock().len());
    assert!(f
        .runtime
        .configure(
            &id,
            values,
            json!({"schemes":{"right":{"username":"right-user","password":"right-password"}}})
        )
        .is_err());
    assert!(f.runtime.test_candidate(&id).await.is_err());
    assert_eq!((seen_a.lock().len(), seen_b.lock().len()), before);
    server_a.abort();
    server_b.abort();
}

#[tokio::test]
async fn clear_credentials_revokes_and_deletes_both_active_and_candidate_references() {
    let f = fixture();
    let (origin, seen, server) = service().await;
    let id = installed(&f, &origin).await;
    let active = f.runtime.bind(&id).unwrap();
    f.runtime
        .configure(
            &id,
            config(&f),
            json!({"username":"candidate-user","password":"candidate-password"}),
        )
        .unwrap();
    let cleared = f.runtime.clear_credentials(&id).unwrap();
    assert!(
        !cleared.enabled && !cleared.architect_enabled && !cleared.configured && !cleared.tested
    );
    assert!(f.runtime.read(&active, "health", json!({})).await.is_err());
    assert_eq!(seen.lock().len(), 1);
    assert!(
        f.vault
            .store
            .list_secrets(&f.db.lock(), &f.envelope)
            .unwrap()
            .is_empty(),
        "clear credentials must clear active ciphertext as well as the candidate"
    );
    assert!(f.runtime.configure(&id, config(&f), json!({})).is_err());
    server.abort();
}
