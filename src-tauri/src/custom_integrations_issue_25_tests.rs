use super::*;
use crate::commands::{ai::ReactEvent, AppState, VaultState};
use crate::vault::InMemoryKeyringStore;
use axum::{
    body::Bytes,
    http::{HeaderMap, Method, Uri},
    Json, Router,
};

type Receipts = Arc<Mutex<Vec<Value>>>;

async fn recorder(receipts: Receipts, kind: &'static str) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, bytes: Bytes| {
            let receipts = receipts.clone();
            async move {
                let auth = headers.get("authorization").unwrap().to_str().unwrap();
                assert!(auth.starts_with(if kind == "builtin" {
                    "Bearer synthetic-only"
                } else {
                    "Basic "
                }));
                let body: Value = if bytes.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes).unwrap()
                };
                let result =
                    json!({"kind":kind,"method":method.as_str(),"path":uri.path(),"body":body});
                receipts.lock().push(result.clone());
                Json(result)
            }
        },
    );
    let worker = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (origin, worker)
}

struct Fixture {
    state: Arc<AppState>,
    receipts: Receipts,
    workers: Vec<tokio::task::JoinHandle<()>>,
    _directory: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let receipts = Arc::new(Mutex::new(Vec::new()));
        let (origin, custom) = recorder(receipts.clone(), "custom").await;
        let (builtin_origin, builtin) = recorder(receipts.clone(), "builtin").await;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.db");
        let mut state = AppState::new(crate::db::open_and_migrate(&path).unwrap(), path);
        state.vault = Arc::new(VaultState::new(
            Arc::new(InMemoryKeyringStore::new()),
            Duration::from_secs(600),
        ));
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
            "Sync the Python sidecar environment before running this acceptance check"
        );
        state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
            python.to_string_lossy().into_owned(),
            vec![
                "-I".into(),
                root.join("sidecar/tests/fixtures/issue_25_sidecar.py")
                    .to_string_lossy()
                    .into_owned(),
                "--grafana-origin".into(),
                builtin_origin,
            ],
        ));
        let envelope = state
            .vault
            .store
            .create_envelope(
                &state.db.lock(),
                "Delegation fixture",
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
                "Delegation fixture",
                Zeroizing::new(b"synthetic-passphrase".to_vec()),
            )
            .unwrap();
        let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
        for name in ["one", "two"] {
            let id = rt.save(None, json!({"name":name,"description":"Controlled delegated service","instructions":"Use the catalog",
                "servers":[format!("{origin}/{name}")],"auth":{"type":"basic"},"fields":[],"sources":[],"warnings":[],
                "operations":[{"id":"health","method":"GET","path":"/health","read_only":true},
                    {"id":"create","method":"POST","path":"/things","read_only":false,"summary":"Create a fixture thing",
                     "request_body":{"required":true,"content":{"application/json":{"schema":{"type":"object","required":["name"],"properties":{"name":{"type":"string"}}}}}}}],"test_operation":"health"})).unwrap().id;
            rt.configure(
                &id,
                json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"]}),
                json!({"username":"fixture","password":"synthetic-native-password"}),
            )
            .unwrap();
            rt.test_connection(&id).await.unwrap();
            rt.activate(&id).unwrap();
            rt.set_availability(&id, true, Some(true)).unwrap();
        }
        receipts.lock().clear();
        Self {
            state: Arc::new(state),
            receipts,
            workers: vec![custom, builtin],
            _directory: directory,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.state.agent.stop();
        for worker in &self.workers {
            worker.abort();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn delegated_graphs_preserve_exact_approvals_and_never_replay_child_requests() {
    let fixture = Fixture::new().await;
    for (message, approve, expected_gets, expected_posts, expected_builtins) in [
        ("issue25 parallel reads", false, 2, 0, 0),
        ("issue25 parallel changes denied", false, 0, 0, 0),
        ("issue25 parallel changes approved", true, 0, 2, 0),
        ("issue25 same integration changes", true, 0, 2, 0),
        ("issue25 builtin mixed", false, 1, 0, 1),
    ] {
        fixture.receipts.lock().clear();
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let previews = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = events.clone();
        let shown = previews.clone();
        let state = fixture.state.clone();
        let receipts = fixture.receipts.clone();
        let channel = tauri::ipc::Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(text) = body else {
                panic!("expected typed event")
            };
            let event: Value = serde_json::from_str(&text).unwrap();
            if event["type"] == "custom_integration_approval_request" {
                let request = &event["request"];
                assert!(["one", "two"].contains(&request["name"].as_str().unwrap()));
                assert_eq!(request["method"], "POST");
                assert!(request["body"]["name"]
                    .as_str()
                    .unwrap()
                    .starts_with("CHANGE issue25 "));
                let already_sent = receipts
                    .lock()
                    .iter()
                    .filter(|receipt| receipt["method"] == "POST")
                    .count();
                assert_eq!(
                    already_sent,
                    if approve { shown.lock().len() } else { 0 },
                    "a child cannot dispatch before its own exact gate"
                );
                let id = request["request_id"].as_str().unwrap();
                crate::commands::custom_integrations::resolve_change(&state, id, approve).unwrap();
                assert!(
                    crate::commands::custom_integrations::resolve_change(&state, id, true).is_err()
                );
                shown.lock().push(request.clone());
            }
            captured.lock().push(event);
            Ok(())
        });
        crate::commands::custom_integrations::run(
            &fixture.state,
            "network-architect",
            message.into(),
            vec![],
            &uuid::Uuid::new_v4().to_string(),
            Some("delegated-native-test"),
            true,
            channel,
        )
        .await
        .unwrap();
        let receipts = fixture.receipts.lock();
        assert_eq!(
            receipts
                .iter()
                .filter(|receipt| receipt["kind"] == "custom" && receipt["method"] == "GET")
                .count(),
            expected_gets
        );
        assert_eq!(
            receipts
                .iter()
                .filter(|receipt| receipt["method"] == "POST")
                .count(),
            expected_posts
        );
        assert_eq!(
            receipts
                .iter()
                .filter(|receipt| receipt["kind"] == "builtin")
                .count(),
            expected_builtins
        );
        if approve {
            let shown = previews.lock();
            assert_eq!(shown.len(), 2);
            assert_ne!(shown[0]["request_id"], shown[1]["request_id"]);
            for request in shown.iter() {
                let path = url::Url::parse(request["url"].as_str().unwrap())
                    .unwrap()
                    .path()
                    .to_owned();
                assert_eq!(
                    receipts
                        .iter()
                        .filter(|receipt| receipt["method"] == "POST"
                            && receipt["path"] == path
                            && receipt["body"] == request["body"])
                        .count(),
                    1
                );
            }
        }
        drop(receipts);
        let events = events.lock();
        assert!(events
            .iter()
            .any(|event| event["type"] == "tool_call" && event["name"] == "delegate_custom_api"));
        assert!(events.iter().any(|event| event["type"] == "tool_result"
            && event["result"]
                .as_str()
                .unwrap_or("")
                .contains("CHILD_ONLY:")));
        assert!(events.iter().any(|event| event["type"] == "final"
            && event["response"]
                .as_str()
                .unwrap_or("")
                .starts_with("Native results:")));
        let tokens: String = events
            .iter()
            .filter(|event| event["type"] == "token")
            .filter_map(|event| event["text"].as_str())
            .collect();
        assert!(
            !tokens.contains("CHILD_ONLY:"),
            "child answer tokens belong to the parent tool result, not the root answer stream"
        );
        assert!(!serde_json::to_string(&*events)
            .unwrap()
            .contains("synthetic-native-password"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn concurrent_delegations_keep_decisions_separate_and_opt_out_closes_stale_authority() {
    let fixture = Fixture::new().await;
    let (sender, mut gates) = tokio::sync::mpsc::unbounded_channel::<(String, Value)>();
    let channel = |owner: &'static str| {
        let sender = sender.clone();
        tauri::ipc::Channel::<ReactEvent>::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(text) = body else {
                panic!("expected typed event")
            };
            let event: Value = serde_json::from_str(&text).unwrap();
            if event["type"] == "custom_integration_approval_request" {
                sender
                    .send((owner.to_owned(), event["request"].clone()))
                    .unwrap();
            }
            Ok(())
        })
    };
    let tab_a = uuid::Uuid::new_v4().to_string();
    let tab_b = uuid::Uuid::new_v4().to_string();
    let a = crate::commands::custom_integrations::run(
        &fixture.state,
        "network-architect",
        "issue25 parallel changes A".into(),
        vec![],
        &tab_a,
        Some("A"),
        false,
        channel("A"),
    );
    let b = crate::commands::custom_integrations::run(
        &fixture.state,
        "network-architect",
        "issue25 parallel changes B".into(),
        vec![],
        &tab_b,
        Some("B"),
        false,
        channel("B"),
    );
    tokio::pin!(a, b);
    let mut pending = std::collections::HashMap::new();
    while pending.len() < 2 {
        tokio::select! {
            result = &mut a => panic!("A ended before a decision: {result:?}"),
            result = &mut b => panic!("B ended before a decision: {result:?}"),
            gate = tokio::time::timeout(Duration::from_secs(15), gates.recv()) => {
                let (owner, request) = gate.unwrap().unwrap();
                pending.insert(owner, request);
            }
        }
    }
    assert!(
        fixture.receipts.lock().is_empty(),
        "both delegated runs are paused before writes"
    );
    assert_ne!(pending["A"]["request_id"], pending["B"]["request_id"]);
    crate::commands::custom_integrations::resolve_change(
        &fixture.state,
        pending["A"]["request_id"].as_str().unwrap(),
        true,
    )
    .unwrap();
    let second_a = tokio::select! {
        result = &mut a => panic!("A ended before its second child decision: {result:?}"),
        result = &mut b => panic!("B ended without its decision: {result:?}"),
        gate = tokio::time::timeout(Duration::from_secs(10), gates.recv()) => {
            let (owner, request) = gate.unwrap().unwrap();
            assert_eq!(owner, "A");
            request
        }
    };
    crate::commands::custom_integrations::resolve_change(
        &fixture.state,
        second_a["request_id"].as_str().unwrap(),
        true,
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(10), &mut a)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fixture.receipts.lock().len(), 2);
    assert!(fixture
        .receipts
        .lock()
        .iter()
        .all(|receipt| receipt["body"]["name"]
            .as_str()
            .unwrap()
            .contains("changes A")));
    let target = pending["B"]["integration_id"].as_str().unwrap();
    let rt = Runtime::new(fixture.state.db.clone(), fixture.state.vault.clone()).unwrap();
    rt.set_availability(target, true, Some(false)).unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(5), &mut b)
        .await
        .unwrap()
        .is_err());
    assert!(crate::commands::custom_integrations::resolve_change(
        &fixture.state,
        pending["B"]["request_id"].as_str().unwrap(),
        true
    )
    .is_err());
    assert_eq!(
        fixture.receipts.lock().len(),
        2,
        "opted-out child authority cannot dispatch or replay"
    );
    assert!(
        rt.bind(target).is_ok(),
        "standalone capability survives Architect opt-out"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn losing_the_sidecar_checkpoint_revokes_a_pending_delegated_change() {
    let fixture = Fixture::new().await;
    let (shown, gate) = tokio::sync::oneshot::channel();
    let shown = Arc::new(Mutex::new(Some(shown)));
    let channel = tauri::ipc::Channel::<ReactEvent>::new(move |body| {
        let tauri::ipc::InvokeResponseBody::Json(text) = body else {
            panic!("expected typed event")
        };
        let event: Value = serde_json::from_str(&text).unwrap();
        if event["type"] == "custom_integration_approval_request" {
            if let Some(shown) = shown.lock().take() {
                shown.send(event["request"].clone()).unwrap();
            }
        }
        Ok(())
    });
    let tab = uuid::Uuid::new_v4().to_string();
    let run = crate::commands::custom_integrations::run(
        &fixture.state,
        "network-architect",
        "issue25 parallel changes restart".into(),
        vec![],
        &tab,
        Some("checkpoint-lost"),
        false,
        channel,
    );
    tokio::pin!(run);
    let request = tokio::select! {
        result = &mut run => panic!("run ended before its decision: {result:?}"),
        request = tokio::time::timeout(Duration::from_secs(15), gate) => request.unwrap().unwrap(),
    };
    assert!(fixture.receipts.lock().is_empty());
    fixture.state.agent.stop();
    // Decide before the native future is polled again: admission, not UI timing,
    // must reject the graph whose process lifetime has ended.
    crate::commands::custom_integrations::resolve_change(
        &fixture.state,
        request["request_id"].as_str().unwrap(),
        true,
    )
    .unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(10), &mut run)
        .await
        .unwrap()
        .is_err());
    assert!(fixture.receipts.lock().is_empty(), "a lost checkpoint must not dispatch a stale delegated action even if the old dialog is approved");
    assert!(crate::commands::custom_integrations::resolve_change(
        &fixture.state,
        request["request_id"].as_str().unwrap(),
        true
    )
    .is_err());
}
