use super::*;
use crate::commands::VaultState;
use crate::vault::InMemoryKeyringStore;
use serde_json::json;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

#[tokio::test]
async fn basic_credentials_enable_only_an_explicitly_tested_and_reviewed_read() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed = requests.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = vec![0; 8192];
            let n = socket.read(&mut bytes).await.unwrap();
            observed
                .lock()
                .push(String::from_utf8_lossy(&bytes[..n]).to_string());
            let body = r#"{"devices":["lab-switch"],"sample-secret":"password-key","encoded:bGFiOnNhbXBsZS1zZWNyZXQ=":"encoded-key","nested":{"echo":"sample-secret"}}"#;
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await.unwrap();
        }
    });
    let db = Arc::new(Mutex::new(
        crate::db::open_and_migrate(std::path::Path::new(":memory:")).unwrap(),
    ));
    let vault = Arc::new(VaultState::new(
        Arc::new(InMemoryKeyringStore::new()),
        Duration::from_secs(600),
    ));
    let envelope = vault
        .store
        .create_envelope(
            &db.lock(),
            "Lab",
            None,
            Zeroizing::new(b"test-only-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Lab",
            Zeroizing::new(b"test-only-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(db, vault.clone()).unwrap();
    let mut draft = definition();
    draft["servers"] = json!([url]);
    draft["auth"] = json!({"type":"basic"});
    let record = rt.save(None, draft).unwrap();
    assert!(
        rt.bind(&record.id).is_err(),
        "drafts have no execution authority"
    );
    rt.configure(
        &record.id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list"]}),
        json!({"username":"lab","password":"sample-secret"}),
    )
    .unwrap();
    assert!(
        rt.activate(&record.id).is_err(),
        "activation requires the explicit test"
    );
    rt.test_connection(&record.id).await.unwrap();
    assert!(rt.activate(&record.id).unwrap().enabled);
    assert_eq!(rt.agents().unwrap()[0].id, record.id);
    let binding = rt.bind(&record.id).unwrap();
    let descriptor = rt.descriptor(&binding).unwrap();
    let planner_json = serde_json::to_string(&descriptor).unwrap();
    assert!(
        !planner_json.contains("sample-secret")
            && !planner_json.contains("vault")
            && !planner_json.contains("http://")
    );
    assert_eq!(descriptor["operations"][0]["executable"], true);
    assert_eq!(descriptor["operations"][1]["executable"], false);
    assert_eq!(
        rt.read(&binding, "list", json!({})).await.unwrap(),
        json!({"devices":["lab-switch"],"[REDACTED]":"password-key","encoded:[REDACTED]":"encoded-key","nested":{"echo":"[REDACTED]"}})
    );
    assert!(rt.read(&binding, "delete", json!({})).await.is_err());
    let records = rt.list().unwrap();
    let public = serde_json::to_string(&records).unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert!(
        !public.contains("sample-secret")
            && !public.contains("\"username\":\"lab\"")
            && !public.contains(&STANDARD.encode("lab:sample-secret"))
            && !public.contains("secret_id")
    );
    for record in &records {
        for data in [&record.values, &record.draft] {
            assert!(
                data.get("credentials").is_none()
                    && data.get("username").is_none()
                    && data.get("password").is_none()
            );
        }
        let fields = record.authentication["schemes"][0]["fields"]
            .as_array()
            .unwrap();
        assert!(fields.iter().any(|field| field["name"] == "username"));
        assert!(fields
            .iter()
            .all(|field| field.get("value").is_none() && field.get("default").is_none()));
        assert_eq!(record.authentication["schemes"][0]["configured"], true);
    }
    rt.set_enabled(&record.id, false).unwrap();
    rt.activate(&record.id).unwrap();
    assert!(
        rt.descriptor(&binding).is_err(),
        "reactivation cannot revive a revoked run"
    );
    assert!(rt.read(&binding, "list", json!({})).await.is_err());
    let binding = rt.bind(&record.id).unwrap();
    assert!(rt.descriptor(&binding).is_ok());
    vault.lock.lock(&envelope.id);
    assert!(rt.read(&binding, "list", json!({})).await.is_err());
    rt.set_enabled(&record.id, false).unwrap();
    assert!(rt.bind(&record.id).is_err());
    assert!(rt.agents().unwrap().is_empty());
    assert_eq!(
        requests.lock().len(),
        2,
        "only the explicit test and approved read reached HTTP"
    );
    for request in requests.lock().iter() {
        assert!(request.starts_with("GET /v1/things HTTP/1.1"));
        assert!(request
            .to_lowercase()
            .contains("authorization: basic bgfionnhbxbszs1zzwnyzxq="));
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar dev environment; run explicitly with --ignored"]
async fn native_stream_resumes_the_real_graph_after_verified_http() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let received = requests.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut data = vec![0; 8192];
            let count = socket.read(&mut data).await.unwrap();
            received
                .lock()
                .push(String::from_utf8_lossy(&data[..count]).to_string());
            let body = r#"{"devices":["real-graph-bridge"]}"#;
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await.unwrap();
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let db = crate::db::open_and_migrate(&path).unwrap();
    let mut state = crate::commands::AppState::new(db, path.clone());
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let python = root.join(if cfg!(windows) {
        "sidecar/.venv/Scripts/python.exe"
    } else {
        "sidecar/.venv/bin/python"
    });
    assert!(
        python.is_file(),
        "Sync the Python sidecar environment before this explicit acceptance check"
    );
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        python.to_string_lossy().into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_22_sidecar.py")
                .to_string_lossy()
                .into_owned(),
        ],
    ));
    let envelope = state
        .vault
        .store
        .create_envelope(
            &state.db.lock(),
            "Native test",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    state
        .vault
        .store
        .unlock_envelope(
            &state.db.lock(),
            &state.vault.lock,
            "Native test",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let mut draft = definition();
    draft["servers"] = json!([url]);
    draft["auth"] = json!({"type":"basic"});
    let record = rt.save(None, draft).unwrap();
    rt.configure(
        &record.id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list"]}),
        json!({"username":"lab","password":"sample-secret"}),
    )
    .unwrap();
    rt.test_connection(&record.id).await.unwrap();
    rt.activate(&record.id).unwrap();
    state
        .vault
        .store
        .add_secret(
            &state.db.lock(),
            &state.vault.lock,
            &envelope.id,
            "api_token",
            "legacy_test_token",
            Zeroizing::new(b"synthetic-legacy-value".to_vec()),
            Default::default(),
        )
        .unwrap();
    let legacy_secrets = crate::commands::ai::_retrieve_vault_secrets(&state, "Native test")
        .await
        .unwrap();
    assert_eq!(
        legacy_secrets.get("legacy_test_token").map(String::as_str),
        Some("synthetic-legacy-value")
    );
    assert!(
        legacy_secrets
            .values()
            .all(|value| !value.contains("sample-secret")),
        "shared vault envelopes must not inject native-only integration credentials into Python"
    );
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = events.clone();
    let channel = tauri::ipc::Channel::new(move |body| {
        let tauri::ipc::InvokeResponseBody::Json(text) = body else {
            panic!("expected typed events")
        };
        captured.lock().push(serde_json::from_str(&text).unwrap());
        Ok(())
    });
    let tab = uuid::Uuid::new_v4().to_string();
    crate::commands::agent_session_set_native(&state, &tab, &record.id).unwrap();
    let selection = crate::commands::agent_session_get_native(&state, &tab)
        .unwrap()
        .unwrap();
    assert_eq!(selection.agent_id, record.id);
    assert!(
        crate::commands::require_ordinary_chat_agent(Some(selection.agent_id)).is_err(),
        "a native custom selection must not fall through to ordinary chat"
    );
    assert!(crate::commands::require_ordinary_chat_agent(None)
        .unwrap()
        .is_none());
    let result = crate::commands::custom_integrations::run(
        &state,
        &record.id,
        "List devices".into(),
        vec![],
        &tab,
        Some("cross-language-test"),
        false,
        channel,
    )
    .await;
    state.agent.stop();
    result.unwrap();
    assert_eq!(
        requests.lock().len(),
        2,
        "one explicit test and one real-graph read"
    );
    let events = events.lock();
    assert!(events
        .iter()
        .any(|event| event["type"] == "tool_call" && event["name"] == "read_custom_api"));
    assert!(events.iter().any(|event| event["type"] == "final"
        && event["response"]
            .as_str()
            .unwrap_or("")
            .contains("real-graph-bridge")));
    assert!(!events
        .iter()
        .any(|event| event["type"] == "custom_integration_read_request"));
    assert!(
        !events.iter().any(|event| event["type"] == "token"),
        "non-streaming answers must not be appended twice"
    );
    let public = serde_json::to_string(&*events).unwrap();
    assert!(!public.contains("sample-secret") && !public.contains("execute_python_code"));
    let reopened = Runtime::new(
        Arc::new(Mutex::new(crate::db::open_and_migrate(&path).unwrap())),
        state.vault.clone(),
    )
    .unwrap();
    assert_eq!(reopened.agents().unwrap()[0].id, record.id);
    server.abort();
}

fn configured(url: &str) -> (Runtime, Arc<VaultState>, String) {
    let db = Arc::new(Mutex::new(
        crate::db::open_and_migrate(std::path::Path::new(":memory:")).unwrap(),
    ));
    let vault = Arc::new(VaultState::new(
        Arc::new(InMemoryKeyringStore::new()),
        Duration::from_secs(600),
    ));
    let envelope = vault
        .store
        .create_envelope(
            &db.lock(),
            "Fixture",
            None,
            Zeroizing::new(b"test-only".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Fixture",
            Zeroizing::new(b"test-only".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(db, vault.clone()).unwrap();
    let mut draft = definition();
    draft["servers"] = json!([url]);
    draft["auth"] = json!({"type":"basic"});
    let id = rt.save(None, draft).unwrap().id;
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list"]}),
        json!({"username":"reader","password":"synthetic-password"}),
    )
    .unwrap();
    (rt, vault, id)
}

#[tokio::test]
async fn cancellation_aborts_an_outstanding_read_and_revokes_its_descriptor() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (sent, waiting) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut test, _) = listener.accept().await.unwrap();
        let mut bytes = [0; 4096];
        assert!(test.read(&mut bytes).await.unwrap() > 0);
        test.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
        )
        .await
        .unwrap();
        let (mut read, _) = listener.accept().await.unwrap();
        assert!(read.read(&mut bytes).await.unwrap() > 0);
        sent.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    let (rt, _, id) = configured(&url);
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let binding = rt.bind_with_cancel(&id, cancelled.clone()).unwrap();
    let read = rt.read(&binding, "list", json!({}));
    tokio::pin!(read);
    tokio::select! {
        result = &mut read => panic!("read unexpectedly finished: {result:?}"),
        _ = waiting => {},
    }
    cancelled.store(true, Ordering::Release);
    let error = tokio::time::timeout(Duration::from_secs(2), &mut read)
        .await
        .expect("Stop must not wait for the HTTP timeout")
        .unwrap_err();
    assert!(error.to_lowercase().contains("cancel"));
    assert!(rt.descriptor(&binding).is_err());
    assert!(rt.read(&binding, "list", json!({})).await.is_err());
    server.abort();
}

#[tokio::test]
async fn reviewed_reads_support_ipv6_literal_servers() {
    let listener = tokio::net::TcpListener::bind("[::1]:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        assert!(socket.read(&mut request).await.unwrap() > 0);
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
    });
    let (rt, _, id) = configured(&url);
    assert_eq!(rt.test_connection(&id).await.unwrap(), json!({"ok":true}));
    server.await.unwrap();
}

#[test]
fn pasted_openapi_inventories_every_operation_without_granting_read_authority() {
    let source = json!({"openapi":"3.0.3","info":{"title":"Lab API","version":"1"},
    "servers":[{"url":"https://api.example.test/v1"}],
    "components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},
    "security":[{"login":[]}],"paths":{
        "/things":{"get":{"operationId":"list"},"post":{"operationId":"create"}},
        "/admin":{"delete":{"operationId":"delete"}},
        "/search":{"get":{"operationId":"search","parameters":[{"in":"query","name":"q"}]}}
    }});
    let draft = import_openapi(&source.to_string()).unwrap();
    assert_eq!(draft["auth"], json!({"type":"basic"}));
    let operations = draft["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 4);
    assert!(operations.iter().all(|op| op["read_only"] == false));
    assert!(
        operations.iter().find(|op| op["id"] == "search").unwrap()["unsupported_reason"]
            .is_string()
    );
    assert!(
        operations.iter().find(|op| op["id"] == "delete").unwrap()["unsupported_reason"].is_null()
    );
    let rt = runtime();
    assert!(!rt.save(None, draft).unwrap().enabled);
}

fn definition() -> Value {
    json!({"name":"Example", "description":"Test inventory", "instructions":"Use catalog",
        "servers":["https://appliance.example.test/v1"],"auth":{"type":"none"},
        "fields":[],"operations":[{"id":"list","method":"GET","path":"/things","read_only":true},
            {"id":"delete","method":"DELETE","path":"/things/{id}","read_only":false}],
        "test_operation":"list","sources":[],"warnings":[]})
}
fn runtime() -> Runtime {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../migrations/V0115__custom_integrations.sql"))
        .unwrap();
    Runtime::new(
        Arc::new(Mutex::new(db)),
        Arc::new(VaultState::new(
            Arc::new(InMemoryKeyringStore::new()),
            Duration::from_secs(600),
        )),
    )
    .unwrap()
}

#[test]
fn saving_a_complete_catalog_creates_only_an_inactive_draft() {
    let rt = runtime();
    let record = rt.save(None, definition()).unwrap();
    assert_eq!(record.draft["operations"].as_array().unwrap().len(), 2);
    assert!(record.active.is_none());
    assert!(!record.enabled && !record.tested);
    assert_eq!(rt.list().unwrap()[0].id, record.id);
}
