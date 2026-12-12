use super::*;
use crate::commands::{ApprovalDecision, VaultState};
use crate::vault::InMemoryKeyringStore;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug)]
struct Received {
    line: String,
    body: Value,
}

async fn fixture() -> (
    Runtime,
    String,
    Arc<Mutex<Vec<Received>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let received = Arc::new(Mutex::new(Vec::new()));
    let log = received.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0; 4096];
            let header_end = loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break None;
                }
                bytes.extend_from_slice(&chunk[..n]);
                assert!(bytes.len() <= 512 * 1024);
                if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    break Some(end + 4);
                }
            };
            let Some(end) = header_end else {
                continue;
            };
            let headers = String::from_utf8_lossy(&bytes[..end]).to_string();
            let length: usize = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .unwrap_or(0);
            while bytes.len() < end + length {
                let n = socket.read(&mut chunk).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&chunk[..n]);
            }
            let body = if length == 0 {
                Value::Null
            } else {
                serde_json::from_slice(&bytes[end..end + length]).unwrap()
            };
            let disconnect = body["name"] == "disconnect";
            let response_case = body["name"].as_str().unwrap_or("").to_owned();
            log.lock().push(Received {
                line: headers.lines().next().unwrap().to_string(),
                body,
            });
            if disconnect {
                continue;
            }
            if response_case == "oversize" {
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2000000\r\nConnection: close\r\n\r\n",
                    )
                    .await
                    .unwrap();
                continue;
            }
            if response_case == "stream-loss" {
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{\"ok\":").await.unwrap();
                continue;
            }
            if response_case == "decoded-limit" {
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
                let _ = socket.write_all(&vec![b' '; 1024 * 1024 + 1]).await;
                continue;
            }
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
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
            "Approval fixture",
            None,
            Zeroizing::new(b"fixture-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Approval fixture",
            Zeroizing::new(b"fixture-passphrase".to_vec()),
        )
        .unwrap();
    let runtime = Runtime::new(db, vault).unwrap();
    let definition = json!({"name":"Approval API","description":"Synthetic API","instructions":"Inspect catalog",
    "servers":[server_url],"auth":{"type":"basic"},"fields":[],"sources":["fixture"],"warnings":[],
    "test_operation":"list","operations":[
        {"id":"list","method":"GET","path":"/health","read_only":true},
        {"id":"search","method":"POST","path":"/search","read_only":true,"request_body":{"content":{"application/json":{"schema":{"type":"object"}}}}},
        {"id":"reset","method":"GET","path":"/reset","read_only":false},
        {"id":"create","method":"POST","path":"/things","read_only":false,"summary":"Create a thing",
         "request_body":{"required":true,"content":{"application/json":{"schema":{"type":"object","required":["name"],"properties":{"name":{"type":"string"}}}}}}}
    ]});
    let id = runtime.save(None, definition).unwrap().id;
    runtime
        .configure(
            &id,
            json!({"vault_envelope_id":envelope.id,"reviewed_reads":["list","search"]}),
            json!({"username":"fixture-reader","password":"synthetic-native-credential"}),
        )
        .unwrap();
    runtime.test_connection(&id).await.unwrap();
    runtime.activate(&id).unwrap();
    (runtime, id, received, server)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn real_graph_waits_for_native_approval_and_replay_never_dispatches_twice() {
    let (runtime, id, received, server) = fixture().await;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("services.db");
    let mut state =
        crate::commands::AppState::new(crate::db::open_and_migrate(&path).unwrap(), path);
    // Wire the real broker fixture's database/vault; unrelated services are not exercised.
    state.db = runtime.db.clone();
    state.vault = runtime.vault.clone();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let python = root.join(if cfg!(windows) {
        "sidecar/.venv/Scripts/python.exe"
    } else {
        "sidecar/.venv/bin/python"
    });
    assert!(python.is_file());
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        python.to_string_lossy().into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_23_sidecar.py")
                .to_string_lossy()
                .into_owned(),
        ],
    ));
    let state = Arc::new(state);
    for approve in [false, true] {
        let output = Arc::new(Mutex::new(Vec::<Value>::new()));
        let events = output.clone();
        let app = state.clone();
        let log = received.clone();
        let request_id = Arc::new(Mutex::new(None::<String>));
        let saved_id = request_id.clone();
        let channel = tauri::ipc::Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(text) = body else {
                panic!("expected typed events")
            };
            let event: Value = serde_json::from_str(&text).unwrap();
            if event["type"] == "custom_integration_approval_request" {
                assert_eq!(
                    log.lock().len(),
                    1,
                    "neither a proposal nor a denial sends HTTP"
                );
                let preview = &event["request"];
                assert_eq!(preview["method"], "POST");
                assert_eq!(
                    preview["body"],
                    json!({"name":if approve {"approved"} else {"denied"}})
                );
                assert!(!text.contains("synthetic-native-credential"));
                let key = preview["request_id"].as_str().unwrap();
                *saved_id.lock() = Some(key.to_string());
                crate::commands::custom_integrations::resolve_change(&app, key, approve).unwrap();
                assert!(
                    crate::commands::custom_integrations::resolve_change(&app, key, true).is_err()
                );
            }
            events.lock().push(event);
            Ok(())
        });
        crate::commands::custom_integrations::run(
            &state,
            &id,
            if approve { "approved" } else { "denied" }.into(),
            vec![],
            &uuid::Uuid::new_v4().to_string(),
            None,
            false,
            channel,
        )
        .await
        .unwrap();
        assert!(
            request_id.lock().is_some(),
            "the actual graph must pause for a native preview"
        );
        assert!(output.lock().iter().any(|event| event["type"] == "final"));
        assert_eq!(received.lock().len(), if approve { 2 } else { 1 });
    }
    assert_eq!(received.lock()[1].body, json!({"name":"approved"}));
    state.agent.stop();
    server.abort();
}

#[tokio::test]
async fn native_registry_cleanup_rejects_expired_cancelled_and_locked_actions() {
    let (runtime, id, received, server) = fixture().await;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("services.db");
    let mut state =
        crate::commands::AppState::new(crate::db::open_and_migrate(&path).unwrap(), path);
    state.db = runtime.db.clone();
    state.vault = runtime.vault.clone();
    let state = Arc::new(state);
    let key = Arc::new(Mutex::new(None::<String>));
    let captured = key.clone();
    let closed = Arc::new(Mutex::new(Vec::<String>::new()));
    let closure_events = closed.clone();
    let channel = tauri::ipc::Channel::new(move |body| {
        let tauri::ipc::InvokeResponseBody::Json(text) = body else {
            panic!("expected JSON")
        };
        let event: Value = serde_json::from_str(&text).unwrap();
        if event["type"] == "custom_integration_approval_request" {
            *captured.lock() = event["request"]["request_id"].as_str().map(str::to_string);
        } else if event["type"] == "custom_integration_approval_closed" {
            closure_events
                .lock()
                .push(event["request_id"].as_str().unwrap().to_string());
        }
        Ok(())
    });
    let binding = runtime.bind(&id).unwrap();
    let args = json!({"body":{"name":"expiry"}});
    assert!(runtime
        .request_change(
            &binding,
            "create",
            args.clone(),
            Duration::from_millis(100),
            |preview| crate::commands::custom_integrations::wait_for_change(
                &state, preview, channel
            )
        )
        .await
        .is_err());
    let expired = key.lock().clone().unwrap();
    assert_eq!(
        *closed.lock(),
        vec![expired.clone()],
        "native expiry must close exactly the owned UI gate"
    );
    assert!(crate::commands::custom_integrations::resolve_change(&state, &expired, true).is_err());
    let flag = Arc::new(AtomicBool::new(false));
    let stop = flag.clone();
    let binding = runtime.bind_with_cancel(&id, flag).unwrap();
    let app = state.clone();
    let channel = tauri::ipc::Channel::new(move |body| {
        let tauri::ipc::InvokeResponseBody::Json(text) = body else {
            panic!("expected JSON")
        };
        let event: Value = serde_json::from_str(&text).unwrap();
        if event["type"] != "custom_integration_approval_request" {
            return Ok(());
        }
        stop.store(true, Ordering::Release);
        crate::commands::custom_integrations::resolve_change(
            &app,
            event["request"]["request_id"].as_str().unwrap(),
            true,
        )
        .unwrap();
        Ok(())
    });
    assert!(runtime
        .request_change(
            &binding,
            "create",
            args.clone(),
            Duration::from_secs(60),
            |preview| crate::commands::custom_integrations::wait_for_change(
                &state, preview, channel
            )
        )
        .await
        .is_err());
    let envelope = runtime.list().unwrap()[0].values["vault_envelope_id"]
        .as_str()
        .unwrap()
        .to_string();
    let binding = runtime.bind(&id).unwrap();
    let app = state.clone();
    let channel = tauri::ipc::Channel::new(move |body| {
        let tauri::ipc::InvokeResponseBody::Json(text) = body else {
            panic!("expected JSON")
        };
        let event: Value = serde_json::from_str(&text).unwrap();
        if event["type"] != "custom_integration_approval_request" {
            return Ok(());
        }
        app.vault.lock.lock(&envelope);
        crate::commands::custom_integrations::resolve_change(
            &app,
            event["request"]["request_id"].as_str().unwrap(),
            true,
        )
        .unwrap();
        Ok(())
    });
    assert!(runtime
        .request_change(
            &binding,
            "create",
            args,
            Duration::from_secs(60),
            |preview| crate::commands::custom_integrations::wait_for_change(
                &state, preview, channel
            )
        )
        .await
        .is_err());
    assert_eq!(received.lock().len(), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn parallel_graphs_only_dispatch_the_individually_approved_snapshot() {
    let (runtime, id, received, server) = fixture().await;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("services.db");
    let mut state =
        crate::commands::AppState::new(crate::db::open_and_migrate(&path).unwrap(), path);
    state.db = runtime.db.clone();
    state.vault = runtime.vault.clone();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let python = root.join(if cfg!(windows) {
        "sidecar/.venv/Scripts/python.exe"
    } else {
        "sidecar/.venv/bin/python"
    });
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        python.to_string_lossy().into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_23_sidecar.py")
                .to_string_lossy()
                .into_owned(),
        ],
    ));
    let state = Arc::new(state);
    let keys = Arc::new(Mutex::new(
        std::collections::HashMap::<String, String>::new(),
    ));
    let ready = Arc::new(tokio::sync::Notify::new());
    let mut tasks = Vec::new();
    for name in ["left", "right"] {
        let captured = keys.clone();
        let notify = ready.clone();
        let app = state.clone();
        let integration = id.clone();
        let channel = tauri::ipc::Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(text) = body else {
                panic!("expected JSON")
            };
            let event: Value = serde_json::from_str(&text).unwrap();
            if event["type"] == "custom_integration_approval_request" {
                let request = &event["request"];
                captured.lock().insert(
                    name.to_string(),
                    request["request_id"].as_str().unwrap().to_string(),
                );
                notify.notify_one();
            }
            Ok(())
        });
        tasks.push(tokio::spawn(async move {
            crate::commands::custom_integrations::run(
                &app,
                &integration,
                name.into(),
                vec![],
                &uuid::Uuid::new_v4().to_string(),
                None,
                false,
                channel,
            )
            .await
        }));
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if keys.lock().len() == 2 {
                break;
            }
            ready.notified().await;
        }
    })
    .await
    .expect("both graphs must pause without monopolizing the bridge");
    assert_eq!(received.lock().len(), 1);
    let decisions = keys.lock().clone();
    crate::commands::custom_integrations::resolve_change(&state, &decisions["right"], true)
        .unwrap();
    crate::commands::custom_integrations::resolve_change(&state, &decisions["left"], false)
        .unwrap();
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert_eq!(received.lock().len(), 2);
    assert_eq!(received.lock()[1].body, json!({"name":"right"}));
    assert!(crate::commands::custom_integrations::resolve_change(
        &state,
        &decisions["right"],
        true
    )
    .is_err());
    state.agent.stop();
    server.abort();
}

#[test]
fn imported_json_changes_are_supported_but_not_classified_as_reads() {
    let source = json!({"openapi":"3.0.3","info":{"title":"Change API"},"servers":[{"url":"https://api.example.test/v1"}],
        "components":{"securitySchemes":{"basic":{"type":"http","scheme":"basic"}}},"security":[{"basic":[]}],
        "paths":{"/health":{"get":{"operationId":"health"}},"/things":{"post":{"operationId":"create","requestBody":{"content":{"application/json":{"schema":{"type":"object"}}}}}}}});
    let draft = import_openapi(&source.to_string()).unwrap();
    let change = draft["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == "create")
        .unwrap();
    assert!(change["unsupported_reason"].is_null());
    assert_eq!(change["read_only"], false);
    assert_eq!(draft["test_operation"], "health");
}

#[tokio::test]
async fn dispatched_writes_with_lost_responses_are_not_replayed() {
    let (runtime, id, received, server) = fixture().await;
    let binding = runtime.bind(&id).unwrap();
    let error = runtime
        .request_change(
            &binding,
            "create",
            json!({"body":{"name":"disconnect"}}),
            Duration::from_secs(60),
            |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
        )
        .await
        .unwrap_err();
    assert!(error.contains("uncertain") && error.contains("No automatic retry"));
    assert_eq!(
        received.lock().len(),
        2,
        "one connection test and one write only"
    );
    server.abort();
}

#[tokio::test]
async fn bounded_large_payload_is_fully_previewed_and_sent_unchanged() {
    let (runtime, id, received, server) = fixture().await;
    let binding = runtime.bind(&id).unwrap();
    let payload = "payload-".repeat(8192);
    let expected = payload.clone();
    runtime
        .request_change(
            &binding,
            "create",
            json!({"body":{"name":payload}}),
            Duration::from_secs(60),
            move |preview| async move {
                assert_eq!(preview.body["name"], expected);
                assert!(preview.has_body);
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap();
    assert_eq!(received.lock()[1].body["name"], "payload-".repeat(8192));
    assert_eq!(received.lock().len(), 2);
    server.abort();
}

#[tokio::test]
async fn every_post_dispatch_response_failure_preserves_uncertain_outcome() {
    let (runtime, id, received, server) = fixture().await;
    let binding = runtime.bind(&id).unwrap();
    for name in ["oversize", "stream-loss", "decoded-limit"] {
        let error = runtime
            .request_change(
                &binding,
                "create",
                json!({"body":{"name":name}}),
                Duration::from_secs(60),
                |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
            )
            .await
            .unwrap_err();
        assert!(
            error.contains("uncertain")
                && error.contains("inspect")
                && error.contains("No automatic retry"),
            "missing dispatched-change warning: {error}"
        );
    }
    assert_eq!(received.lock().len(), 4);
    server.abort();
}

#[tokio::test]
async fn side_effects_not_verbs_choose_automatic_read_or_approval() {
    let (runtime, id, received, server) = fixture().await;
    let binding = runtime.bind(&id).unwrap();
    assert_eq!(
        runtime
            .read(&binding, "search", json!({"body":{"filter":"all"}}))
            .await
            .unwrap(),
        json!({"ok":true})
    );
    assert!(runtime
        .read(&binding, "reset", json!({"approved":true}))
        .await
        .is_err());
    assert_eq!(received.lock().len(), 2);
    runtime
        .request_change(
            &binding,
            "reset",
            json!({}),
            Duration::from_secs(60),
            |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
        )
        .await
        .unwrap();
    assert_eq!(received.lock().len(), 3);
    assert_eq!(received.lock()[1].line, "POST /v1/search HTTP/1.1");
    assert_eq!(received.lock()[2].line, "GET /v1/reset HTTP/1.1");
    server.abort();
}

#[tokio::test]
async fn edits_expiry_and_revocation_never_dispatch() {
    let (runtime, id, received, server) = fixture().await;
    let binding = runtime.bind(&id).unwrap();
    let args = json!({"body":{"name":"first"}});
    assert!(runtime
        .request_change(
            &binding,
            "create",
            args.clone(),
            Duration::from_secs(60),
            |_| async { Ok(ApprovalDecision::Run(json!({"body":{"name":"edited"}}))) }
        )
        .await
        .is_err());
    assert!(runtime
        .request_change(
            &binding,
            "create",
            args.clone(),
            Duration::from_millis(1),
            |_| async {
                tokio::time::sleep(Duration::from_millis(10)).await;
                Ok(ApprovalDecision::Run(Value::Null))
            }
        )
        .await
        .is_err());
    assert!(runtime
        .request_change(
            &binding,
            "create",
            json!({"body":{"name":"first"},"approved":true}),
            Duration::from_secs(60),
            |_| async { panic!("model grant fields must be rejected before asking") }
        )
        .await
        .is_err());
    let before = &runtime;
    let selected = &id;
    assert!(runtime
        .request_change(
            &binding,
            "create",
            args,
            Duration::from_secs(60),
            |_| async {
                before.set_enabled(selected, false).unwrap();
                before.activate(selected).unwrap();
                Ok(ApprovalDecision::Run(Value::Null))
            }
        )
        .await
        .is_err());
    assert_eq!(received.lock().len(), 1);
    server.abort();
}

#[tokio::test]
async fn denial_sends_nothing_and_approval_sends_exactly_the_previewed_json() {
    let (runtime, id, received, server) = fixture().await;
    let binding = runtime.bind(&id).unwrap();
    let arguments = json!({"body":{"name":"first"}});
    let before = received.clone();
    let denied = runtime
        .request_change(
            &binding,
            "create",
            arguments.clone(),
            Duration::from_secs(60),
            move |preview| async move {
                assert_eq!(
                    before.lock().len(),
                    1,
                    "only the explicit connection test has reached HTTP"
                );
                assert_eq!(preview.method, "POST");
                assert_eq!(preview.body, json!({"name":"first"}));
                assert!(!serde_json::to_string(&preview)
                    .unwrap()
                    .contains("synthetic-native-credential"));
                Ok(ApprovalDecision::Reject)
            },
        )
        .await;
    assert!(denied.is_err());
    assert_eq!(received.lock().len(), 1);
    let before = received.clone();
    let expected_id = id.clone();
    let result = runtime
        .request_change(
            &binding,
            "create",
            arguments,
            Duration::from_secs(60),
            move |preview| async move {
                assert_eq!(before.lock().len(), 1);
                assert_eq!(preview.integration_id, expected_id);
                assert!(preview.url.ends_with("/v1/things"));
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap();
    assert_eq!(result, json!({"ok":true}));
    let requests = received.lock();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].line, "POST /v1/things HTTP/1.1");
    assert_eq!(requests[1].body, json!({"name":"first"}));
    server.abort();
}
