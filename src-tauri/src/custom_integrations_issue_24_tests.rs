use super::*;
use crate::commands::VaultState;
use crate::vault::InMemoryKeyringStore;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn architect_opt_in_is_explicit_and_opt_out_revokes_only_architect_authority() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let received = Arc::new(Mutex::new(Vec::new()));
    let observed = received.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = [0; 4096];
            let count = socket.read(&mut bytes).await.unwrap();
            observed
                .lock()
                .push(String::from_utf8_lossy(&bytes[..count]).to_string());
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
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
            "Architect fixture",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Architect fixture",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(db.clone(), vault.clone()).unwrap();
    let id = rt.save(None, json!({"name":"Controlled API","description":"Test service","instructions":"Use catalog",
        "servers":[origin],"auth":{"type":"basic"},"fields":[],"sources":[],"warnings":[],
        "operations":[{"id":"health","method":"GET","path":"/health","read_only":true}],"test_operation":"health"})).unwrap().id;
    assert!(!rt.list().unwrap()[0].architect_enabled);
    assert!(rt
        .bind_architect(&id, Arc::new(AtomicBool::new(false)))
        .is_err());
    assert!(
        rt.set_availability(&id, false, Some(true)).is_err(),
        "an inactive draft cannot opt in"
    );
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"]}),
        json!({"username":"fixture","password":"synthetic-password"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let standalone = rt.bind(&id).unwrap();
    assert!(
        rt.bind_architect(&id, Arc::new(AtomicBool::new(false)))
            .is_err(),
        "activation is not Architect consent"
    );
    rt.set_availability(&id, true, Some(true)).unwrap();
    let architect = rt
        .bind_architect(&id, Arc::new(AtomicBool::new(false)))
        .unwrap();
    assert_eq!(
        rt.read(&architect, "health", json!({})).await.unwrap(),
        json!({"ok":true})
    );
    let reopened = Runtime::new(db, vault.clone()).unwrap();
    assert!(
        reopened.list().unwrap()[0].architect_enabled,
        "opt-in is durable native state"
    );
    reopened.set_availability(&id, true, Some(false)).unwrap();
    assert!(rt.read(&architect, "health", json!({})).await.is_err());
    assert!(rt
        .bind_architect(&id, Arc::new(AtomicBool::new(false)))
        .is_err());
    assert_eq!(
        rt.read(&standalone, "health", json!({})).await.unwrap(),
        json!({"ok":true})
    );
    rt.set_availability(&id, true, Some(true)).unwrap();
    assert!(
        rt.descriptor(&architect).is_err(),
        "re-opting in cannot revive a revoked lease"
    );
    let fresh = rt
        .bind_architect(&id, Arc::new(AtomicBool::new(false)))
        .unwrap();
    let (shown, waiting) = tokio::sync::oneshot::channel();
    let proposal = rt.request_change(
        &fresh,
        "health",
        json!({}),
        Duration::from_secs(300),
        |_| async {
            shown.send(()).unwrap();
            std::future::pending::<Result<ApprovalDecision, String>>().await
        },
    );
    tokio::pin!(proposal);
    tokio::select! {
        result = &mut proposal => panic!("proposal ended before review: {result:?}"),
        _ = waiting => {},
    }
    rt.set_availability(&id, true, Some(false)).unwrap();
    let error = tokio::time::timeout(Duration::from_secs(2), &mut proposal)
        .await
        .expect("opt-out must close pending authority without waiting for user or expiry")
        .unwrap_err();
    assert!(error.contains("stale"));
    rt.set_enabled(&id, false).unwrap();
    assert!(rt.descriptor(&fresh).is_err());
    assert_eq!(
        received.lock().len(),
        3,
        "only test, opted-in read and unaffected standalone read reached HTTP"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn architect_root_uses_native_catalog_reads_and_exact_non_replaying_approvals() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let received = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let observed = received.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut data = Vec::new();
            let mut chunk = [0; 4096];
            let end = loop {
                let count = socket.read(&mut chunk).await.unwrap();
                assert!(count > 0);
                data.extend_from_slice(&chunk[..count]);
                if let Some(end) = data.windows(4).position(|part| part == b"\r\n\r\n") {
                    break end + 4;
                }
            };
            let headers = String::from_utf8_lossy(&data[..end]).to_string();
            let length = headers
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            while data.len() < end + length {
                let count = socket.read(&mut chunk).await.unwrap();
                assert!(count > 0);
                data.extend_from_slice(&chunk[..count]);
            }
            let body = if length == 0 {
                Value::Null
            } else {
                serde_json::from_slice(&data[end..end + length]).unwrap()
            };
            observed
                .lock()
                .push((headers.lines().next().unwrap().to_string(), body));
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
        }
    });
    let builtin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let builtin_origin = format!("http://{}", builtin_listener.local_addr().unwrap());
    let builtin_requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let builtin_observed = builtin_requests.clone();
    let (stop_entered, stop_observed) = tokio::sync::oneshot::channel();
    let (release_stop, stop_released) = tokio::sync::oneshot::channel();
    let builtin_server = tokio::spawn(async move {
        let mut stop_entered = Some(stop_entered);
        let mut stop_released = Some(stop_released);
        loop {
            let (mut socket, _) = builtin_listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0; 4096];
            while !bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                let count = socket.read(&mut chunk).await.unwrap();
                assert!(count > 0 && bytes.len() + count < 8192);
                bytes.extend_from_slice(&chunk[..count]);
            }
            let count = {
                let mut log = builtin_observed.lock();
                log.push(String::from_utf8(bytes).unwrap());
                log.len()
            };
            if count == 2 {
                stop_entered.take().unwrap().send(()).unwrap();
                stop_released.take().unwrap().await.unwrap();
            }
            let body = r#"{"source":"builtin-real"}"#;
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let mut state =
        crate::commands::AppState::new(crate::db::open_and_migrate(&path).unwrap(), path);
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
        "Sync the Python development environment first"
    );
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        python.to_string_lossy().into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_24_sidecar.py")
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
            "Root fixture",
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
            "Root fixture",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    for name in ["one", "two"] {
        let id = rt.save(None, json!({"name":name,"description":"Controlled service","instructions":"Use catalog",
            "servers":[format!("{origin}/{name}")],"auth":{"type":"basic"},"fields":[],"sources":[],"warnings":[],
            "operations":[{"id":"health","method":"GET","path":"/health","read_only":true},
                {"id":"create","method":"POST","path":"/things","read_only":false,"request_body":{"required":true,"content":{"application/json":{"schema":{"type":"object","required":["name"],"properties":{"name":{"type":"string"}}}}}}}],"test_operation":"health"})).unwrap().id;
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
    let state = Arc::new(state);
    for (message, decision, expected) in [
        ("issue24 parallel reads", false, 4),
        ("issue24 parallel changes denied", false, 4),
        ("issue24 parallel changes approved", true, 6),
        ("issue24 builtin mixed", false, 7),
    ] {
        let events = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = events.clone();
        let app = state.clone();
        let recorded = received.clone();
        let change_count = recorded
            .lock()
            .iter()
            .filter(|(line, _)| line.starts_with("POST "))
            .count();
        let channel = tauri::ipc::Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(text) = body else {
                panic!("expected typed event")
            };
            let event: Value = serde_json::from_str(&text).unwrap();
            if event["type"] == "custom_integration_approval_request" {
                let pending_id = event["request"]["request_id"].as_str().unwrap();
                assert!(event["request"]["integration_id"]
                    .as_str()
                    .unwrap()
                    .starts_with(ID_PREFIX));
                if !decision {
                    assert_eq!(
                        recorded
                            .lock()
                            .iter()
                            .filter(|(line, _)| line.starts_with("POST "))
                            .count(),
                        change_count
                    );
                }
                crate::commands::custom_integrations::resolve_change(&app, pending_id, decision)
                    .unwrap();
                assert!(crate::commands::custom_integrations::resolve_change(
                    &app, pending_id, true
                )
                .is_err());
            }
            captured.lock().push(event);
            Ok(())
        });
        crate::commands::custom_integrations::run(
            &state,
            "network-architect",
            message.into(),
            vec![],
            &uuid::Uuid::new_v4().to_string(),
            Some("root-native-test"),
            false,
            channel,
        )
        .await
        .unwrap();
        assert_eq!(received.lock().len(), expected);
        let events = events.lock();
        assert!(events
            .iter()
            .any(|event| event["type"] == "custom_integration_run_started"));
        assert!(events.iter().any(|event| event["type"] == "final"
            && event["response"]
                .as_str()
                .unwrap()
                .contains("Native results:")));
        let visible = serde_json::to_string(&*events).unwrap();
        assert!(
            !visible.contains("synthetic-native-password")
                && !visible.contains("execute_python_code")
        );
    }
    {
        let log = received.lock();
        assert_eq!(
            log.iter()
                .filter(|(line, _)| line.starts_with("POST /one/things "))
                .count(),
            1
        );
        assert_eq!(
            log.iter()
                .filter(|(line, _)| line.starts_with("POST /two/things "))
                .count(),
            1
        );
        assert!(log
            .iter()
            .filter(|(line, _)| line.starts_with("POST "))
            .all(|(_, body)| body == &json!({"name":"issue24 parallel changes approved"})));
    }
    {
        let builtin_log = builtin_requests.lock();
        assert_eq!(
            builtin_log.len(),
            1,
            "one vetted builtin read shared the actual root turn"
        );
        assert!(builtin_log[0].starts_with("GET /api/health HTTP/1.1"));
        assert!(builtin_log[0]
            .to_lowercase()
            .contains("authorization: bearer synthetic-only"));
    }
    let stop_tab = uuid::Uuid::new_v4().to_string();
    let stop_events = tauri::ipc::Channel::new(|_| Ok(()));
    let stopped = crate::commands::custom_integrations::run(
        &state,
        "network-architect",
        "issue24 stop builtin".into(),
        vec![],
        &stop_tab,
        Some("root-stop-test"),
        false,
        stop_events,
    );
    tokio::pin!(stopped);
    tokio::select! {
        result = &mut stopped => panic!("run ended before the builtin request: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(10), stop_observed) => { result.unwrap().unwrap(); },
    }
    assert!(crate::commands::chat_cancellation::request_cancel(
        &state.cancel_flags,
        &stop_tab,
        Some("root-stop-test")
    )
    .unwrap());
    release_stop.send(()).unwrap();
    assert!(tokio::time::timeout(Duration::from_secs(5), &mut stopped)
        .await
        .unwrap()
        .is_err());
    assert_eq!(
        builtin_requests.lock().len(),
        2,
        "Stop must prevent subsequent builtin requests, not merely hide their events"
    );
    state.agent.stop();
    server.abort();
    builtin_server.abort();
}
