//! Public Runtime lifecycle -> recording HTTP; expected encodings are literal OAS examples.
use super::*;
use crate::vault::InMemoryKeyringStore;
use axum::{
    body::Bytes,
    http::{HeaderMap, Method, Uri},
    Router,
};

struct Api {
    origin: String,
    receipts: Arc<Mutex<Vec<Value>>>,
    response: Arc<Mutex<(String, Vec<u8>)>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Api {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn api() -> Api {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let receipts = Arc::new(Mutex::new(Vec::new()));
    let seen = receipts.clone();
    let response = Arc::new(Mutex::new((
        "application/json".to_owned(),
        b"{\"ok\":true}".to_vec(),
    )));
    let reply = response.clone();
    let task = tokio::spawn(async move {
        axum::serve(listener,Router::new().fallback(move|method:Method,uri:Uri,headers:HeaderMap,body:Bytes|{let seen=seen.clone();let reply=reply.clone();async move{
        seen.lock().push(json!({"method":method.as_str(),"target":uri.to_string(),"headers":headers.iter().map(|(k,v)|(k.as_str(),v.to_str().unwrap_or(""))).collect::<std::collections::BTreeMap<_,_>>(),"body":String::from_utf8_lossy(&body),"bytes":body.to_vec()}));
        let (content_type,bytes)=reply.lock().clone();
        let mut headers=HeaderMap::new();headers.insert("content-type",content_type.parse().unwrap());
        (headers,bytes)
    }})).await.unwrap();
    });
    Api {
        origin,
        receipts,
        response,
        task,
    }
}
fn setup() -> (Runtime, Arc<VaultState>, String) {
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
            "Payload fixture",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Payload fixture",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    (Runtime::new(db, vault.clone()).unwrap(), vault, envelope.id)
}
fn document(origin: &str, paths: Value) -> Value {
    let mut paths = paths.as_object().unwrap().clone();
    paths.insert("/health".into(), json!({"get":{"operationId":"health"}}));
    let mut draft=import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Native payload fixture","version":"1"},"servers":[{"url":origin}],"components":{"securitySchemes":{"basic":{"type":"http","scheme":"basic"}}},"security":[{"basic":[]}],"paths":paths}).to_string()).unwrap();
    for op in draft["operations"].as_array_mut().unwrap() {
        op["read_only"] = json!(op["method"] == "GET");
    }
    draft["test_operation"] = json!("health");
    draft
}
async fn activate(
    rt: &Runtime,
    envelope: &str,
    draft: Value,
    reads: Value,
) -> (String, ReadBinding) {
    let id = rt.save(None, draft).unwrap().id;
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope,"reviewed_reads":reads}),
        json!({"username":"fixture-user","password":"fixture-password"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    (id, binding)
}
#[tokio::test]
async fn review_32_template_reads_cannot_dispatch_a_more_specific_unreviewed_operation() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let mut draft = document(
        &api.origin,
        json!({"/items/{name}":{"get":{"operationId":"lookup","parameters":[{"in":"path","name":"name","required":true,"schema":{"type":"string"}}]}},"/items/purge":{"get":{"operationId":"purge"}}}),
    );
    draft["operations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|op| op["id"] == "purge")
        .unwrap()["read_only"] = json!(false);
    let (_id, binding) = activate(&rt, &envelope, draft, json!(["health", "lookup"])).await;
    api.receipts.lock().clear();
    let bypass = rt
        .read(&binding, "lookup", json!({"path":{"name":"purge"}}))
        .await;
    assert!(bypass.is_err(), "{bypass:?}");
    assert!(api.receipts.lock().is_empty());
    assert!(rt
        .request_change(
            &binding,
            "lookup",
            json!({"path":{"name":"purge"}}),
            Duration::from_secs(30),
            |_| async { panic!("Wrong resolved contract cannot reach approval") }
        )
        .await
        .is_err());
    assert!(api.receipts.lock().is_empty());
    rt.request_change(
        &binding,
        "purge",
        json!({}),
        Duration::from_secs(30),
        |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
    )
    .await
    .unwrap();
    assert_eq!(api.receipts.lock().len(), 1);
}
#[tokio::test]
async fn review_32_path_argument_data_is_never_reinterpreted_as_another_slot() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    for reversed in [false, true] {
        let mut parameters = vec![
            json!({"in":"path","name":"one","required":true,"schema":{"type":"string","enum":["{two}"]}}),
            json!({"in":"path","name":"two","required":true,"schema":{"type":"string"}}),
        ];
        if reversed {
            parameters.reverse();
        }
        let draft = document(
            &api.origin,
            json!({"/items/{one}/{two}":{"get":{"operationId":"lookup","parameters":parameters}}}),
        );
        let (_id, binding) = activate(&rt, &envelope, draft, json!(["health", "lookup"])).await;
        api.receipts.lock().clear();
        rt.read(
            &binding,
            "lookup",
            json!({"path":{"one":"{two}","two":"actual"}}),
        )
        .await
        .unwrap();
        assert_eq!(api.receipts.lock()[0]["target"], "/items/%7Btwo%7D/actual");
    }
}
#[tokio::test]
async fn review_32_form_root_enum_is_enforced_before_any_native_decision_or_dispatch() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    for kind in ["application/x-www-form-urlencoded", "multipart/form-data"] {
        let mut content = json!({});
        content[kind] = json!({"schema":{"type":"object","enum":[{"mode":"safe"}],"properties":{"mode":{"type":"string"}}}});
        let draft = document(
            &api.origin,
            json!({"/submit":{"post":{"operationId":"submit","requestBody":{"content":content}}}}),
        );
        let (_id, binding) = activate(&rt, &envelope, draft, json!(["health"])).await;
        api.receipts.lock().clear();
        let result = rt
            .request_change(
                &binding,
                "submit",
                json!({"body":{"mode":"unsafe"}}),
                Duration::from_secs(30),
                |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
            )
            .await;
        assert!(result.is_err(), "{kind}: {result:?}");
        assert!(api.receipts.lock().is_empty());
        rt.request_change(
            &binding,
            "submit",
            json!({"body":{"mode":"safe"}}),
            Duration::from_secs(30),
            |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
        )
        .await
        .unwrap();
        let body = api.receipts.lock()[0]["body"].as_str().unwrap().to_owned();
        assert!(
            body == "mode=safe" || body.contains("\r\n\r\nsafe\r\n"),
            "{body}"
        );
    }
}
#[tokio::test]
async fn review_32_native_response_capabilities_survive_credentials_matching_native_words() {
    let api = api().await;
    for (password, expected_mime) in [
        ("result", "text/plain"),
        ("binary", "text/plain"),
        ("text", "[REDACTED]/plain"),
    ] {
        let (rt, _vault, envelope) = setup();
        let draft = document(&api.origin, json!({"/data":{"get":{"operationId":"data"}}}));
        let id = rt.save(None, draft).unwrap().id;
        *api.response.lock() = ("application/json".into(), b"{}".to_vec());
        rt.configure(
            &id,
            json!({"vault_envelope_id":envelope,"reviewed_reads":["health","data"]}),
            json!({"username":"fixture-user","password":password}),
        )
        .unwrap();
        rt.test_connection(&id).await.unwrap();
        rt.activate(&id).unwrap();
        let binding = rt.bind(&id).unwrap();
        *api.response.lock() = ("application/octet-stream".into(), vec![0, 255]);
        let result = rt.read(&binding, "data", json!({})).await.unwrap();
        assert_eq!(result["type"], "binary");
        let handle = result["handle_id"].as_str().unwrap();
        assert_eq!(rt.response_content(&id, handle).unwrap()["base64"], "AP8=");
        *api.response.lock() = (
            "text/plain".into(),
            format!("echo: {password}").into_bytes(),
        );
        assert_eq!(
            rt.read(&binding, "data", json!({})).await.unwrap(),
            json!({"type":"text","content_type":expected_mime,"text":"echo: [REDACTED]"})
        );
    }
}
#[tokio::test]
async fn multipart_field_names_are_mime_quoted_not_silently_urlencoded() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let draft = document(
        &api.origin,
        json!({"/form":{"post":{"operationId":"form","requestBody":{"content":{"multipart/form-data":{"schema":{"type":"object","properties":{"field name":{"type":"string"}}}}}}}}}),
    );
    let (_id, binding) = activate(&rt, &envelope, draft, json!(["health"])).await;
    api.receipts.lock().clear();
    rt.request_change(
        &binding,
        "form",
        json!({"body":{"field name":"hello"}}),
        Duration::from_secs(30),
        |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
    )
    .await
    .unwrap();
    let receipt = api.receipts.lock()[0].clone();
    let boundary = receipt["headers"]["content-type"]
        .as_str()
        .unwrap()
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap();
    assert_eq!(receipt["body"],format!("--{boundary}\r\nContent-Disposition: form-data; name=\"field name\"\r\n\r\nhello\r\n--{boundary}--\r\n"));
}
#[tokio::test]
async fn staged_files_follow_active_configuration_and_explicit_revocation() {
    let api = api().await;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("selected.bin");
    std::fs::write(&path, b"approved bytes").unwrap();
    for action in [
        "cancel",
        "configure",
        "activate",
        "disable",
        "lock",
        "withdraw",
    ] {
        let (rt, vault, envelope) = setup();
        let draft = document(
            &api.origin,
            json!({"/upload":{"post":{"operationId":"upload","requestBody":{"content":{"multipart/form-data":{"schema":{"type":"object","properties":{"attachment":{"type":"string","format":"binary"}}}}}}}}}),
        );
        let (id, _binding) = activate(&rt, &envelope, draft, json!(["health"])).await;
        let original_authorization =
            api.receipts.lock().last().unwrap()["headers"]["authorization"].clone();
        let handle = rt.stage_selected_file(&id, &path).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let binding = rt.bind_with_cancel(&id, cancel.clone()).unwrap();
        api.receipts.lock().clear();
        let result = rt
            .request_change(
                &binding,
                "upload",
                json!({"body":{"attachment":{"file_handle":handle.id}}}),
                Duration::from_secs(30),
                |_| async {
                    match action {
                        "cancel" => cancel.store(true, Ordering::Release),
                        "configure" | "activate" => {
                            rt.configure(
                                &id,
                                json!({"vault_envelope_id":envelope,"reviewed_reads":["health"]}),
                                json!({"username":"fixture-user","password":"replacement"}),
                            )
                            .unwrap();
                            if action == "activate" {
                                let tested = rt.test_candidate(&id).await.unwrap();
                                {
                                    let seen = api.receipts.lock();
                                    assert_eq!(seen.len(), 1);
                                    assert_eq!(seen[0]["target"], "/health");
                                    assert_ne!(
                                        seen[0]["headers"]["authorization"],
                                        original_authorization
                                    );
                                }
                                api.receipts.lock().clear();
                                rt.activate_checked(
                                    &id,
                                    tested["revision"].as_u64().unwrap(),
                                    tested["test_receipt"].as_str().unwrap(),
                                )
                                .unwrap();
                            }
                        }
                        "disable" => {
                            rt.set_enabled(&id, false).unwrap();
                        }
                        "lock" => {
                            vault.lock.lock(&envelope);
                        }
                        "withdraw" => {
                            rt.remove_file(&id, &handle.id).unwrap();
                        }
                        _ => unreachable!(),
                    }
                    Ok(ApprovalDecision::Run(Value::Null))
                },
            )
            .await;
        if action == "configure" {
            assert!(
                result.is_ok(),
                "Draft configuration must preserve active file authority: {result:?}"
            );
            let seen = api.receipts.lock();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0]["target"], "/upload");
            assert_eq!(seen[0]["headers"]["authorization"], original_authorization);
            assert!(seen[0]["body"].as_str().unwrap().contains("approved bytes"));
        } else {
            assert!(result.is_err(), "{action}: {result:?}");
            assert!(api.receipts.lock().is_empty(), "{action}");
        }
    }
}
#[tokio::test]
async fn aliased_template_names_cannot_select_a_conflicting_contract() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let draft = document(
        &api.origin,
        json!({"/same/{one}":{"get":{"operationId":"first","parameters":[{"in":"path","name":"one","required":true,"schema":{"type":"string"}}]}},"/same/{two}":{"get":{"operationId":"second","parameters":[{"in":"path","name":"two","required":true,"schema":{"type":"integer"}}]}}}),
    );
    let (_id, binding) = activate(&rt, &envelope, draft, json!(["health"])).await;
    api.receipts.lock().clear();
    let descriptor = rt.descriptor(&binding).unwrap();
    for op in descriptor["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["id"] != "health")
    {
        assert_eq!(op["can_change"], false);
        assert!(op["unsupported_reason"]
            .as_str()
            .unwrap()
            .contains("Conflicting"));
    }
    assert!(rt
        .request_change(
            &binding,
            "first",
            json!({"path":{"one":"42"}}),
            Duration::from_secs(30),
            |_| async { panic!("Ambiguous contract cannot reach approval") }
        )
        .await
        .is_err());
    assert!(api.receipts.lock().is_empty());
}
#[tokio::test]
async fn object_label_matrix_deepobject_encodings_are_literal_and_collisions_fail_closed() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let object =
        json!({"type":"object","properties":{"G":{"type":"integer"},"R":{"type":"integer"}}});
    let draft = document(
        &api.origin,
        json!({"/colors/{label}/{matrix}/{simple}":{"get":{"operationId":"styles","parameters":[
        {"in":"path","name":"label","required":true,"style":"label","explode":true,"schema":{"type":"array","items":{"type":"string"}}},
        {"in":"path","name":"matrix","required":true,"style":"matrix","explode":true,"schema":object},
        {"in":"path","name":"simple","required":true,"style":"simple","explode":false,"schema":object},
        {"in":"query","name":"spaces","style":"spaceDelimited","schema":{"type":"array","items":{"type":"string"}}},
        {"in":"query","name":"pipes","style":"pipeDelimited","schema":{"type":"array","items":{"type":"string"}}},
        {"in":"query","name":"filter","style":"deepObject","explode":true,"schema":object},
        {"in":"header","name":"X-Object","style":"simple","explode":true,"schema":object}
    ]}},"/collision":{"get":{"operationId":"collision","parameters":[
        {"in":"query","name":"object","style":"form","explode":true,"schema":{"type":"object","properties":{"tag":{"type":"string"}}}},
        {"in":"query","name":"tag","schema":{"type":"array","items":{"type":"string"}}}
    ]}},"/prefix/.{suffix}":{"get":{"operationId":"dot","parameters":[{"in":"path","name":"suffix","required":true,"schema":{"type":"string"}}]}}}),
    );
    let (_id, binding) = activate(
        &rt,
        &envelope,
        draft,
        json!(["health", "styles", "collision", "dot"]),
    )
    .await;
    api.receipts.lock().clear();
    rt.read(&binding,"styles",json!({"path":{"label":["blue","black"],"matrix":{"R":100,"G":200},"simple":{"R":100,"G":200}},"query":{"spaces":["blue","black"],"pipes":["red blue","green"],"filter":{"R":100,"G":200}},"headers":{"X-Object":{"R":100,"G":200}}})).await.unwrap();
    let receipt = api.receipts.lock()[0].clone();
    assert_eq!(receipt["target"],"/colors/.blue.black/;R=100;G=200/R,100,G,200?spaces=blue%20black&pipes=red%20blue|green&filter%5BR%5D=100&filter%5BG%5D=200");
    assert_eq!(receipt["headers"]["x-object"], "R=100,G=200");
    assert!(rt
        .read(
            &binding,
            "collision",
            json!({"query":{"object":{"tag":"override"},"tag":["bound"]}})
        )
        .await
        .is_err());
    assert!(rt
        .read(&binding, "dot", json!({"path":{"suffix":""}}))
        .await
        .is_err());
    assert_eq!(api.receipts.lock().len(), 1);
}
#[tokio::test]
async fn native_preview_masks_json_escaped_and_form_encoded_credentials_without_changing_private_bytes(
) {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let draft = document(
        &api.origin,
        json!({"/submit":{"post":{"operationId":"submit","requestBody":{"content":{"application/json":{"schema":{"type":"object","properties":{"name":{"type":"string"}}}},"application/x-www-form-urlencoded":{"schema":{"type":"object","properties":{"name":{"type":"string"}}}}}}}}}),
    );
    let id = rt.save(None, draft).unwrap().id;
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope,"reviewed_reads":["health"]}),
        json!({"username":"fixture-user","password":"a\"b c+"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    api.receipts.lock().clear();
    for kind in ["application/json", "application/x-www-form-urlencoded"] {
        rt.request_change(
            &binding,
            "submit",
            json!({"content_type":kind,"body":{"name":"a\"b c+"}}),
            Duration::from_secs(30),
            |preview| async move {
                assert_eq!(preview.body["name"], "[REDACTED]");
                let serialized = preview.serialized_body.as_str().unwrap();
                assert!(
                    !serialized.contains("a\\\"b c+") && !serialized.contains("a%22b+c%2B"),
                    "{serialized}"
                );
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap();
    }
    assert_eq!(api.receipts.lock()[0]["body"], "{\"name\":\"a\\\"b c+\"}");
    assert_eq!(api.receipts.lock()[1]["body"], "name=a%22b+c%2B");
}
#[tokio::test]
async fn swagger_formdata_honors_default_csv_and_unsupported_constraints_remain_visible() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let mut draft=import_openapi(&json!({"swagger":"2.0","info":{"title":"Swagger payloads","version":"1"},"schemes":["http"],"host":api.origin.strip_prefix("http://").unwrap(),"basePath":"/","securityDefinitions":{"basic":{"type":"basic"}},"security":[{"basic":[]}],
        "paths":{"/health":{"get":{"operationId":"health"}},"/submit":{"post":{"operationId":"submit","consumes":["application/x-www-form-urlencoded"],"parameters":[{"in":"formData","name":"tags","type":"array","items":{"type":"string"}}]}},
        "/constrained":{"get":{"operationId":"constrained","parameters":[{"in":"query","name":"labels","type":"array","items":{"type":"string"},"minItems":5}]}}}}).to_string()).unwrap();
    for op in draft["operations"].as_array_mut().unwrap() {
        op["read_only"] = json!(op["id"] == "health");
    }
    draft["test_operation"] = json!("health");
    let (_id, binding) = activate(&rt, &envelope, draft, json!(["health"])).await;
    api.receipts.lock().clear();
    let result = rt
        .request_change(
            &binding,
            "submit",
            json!({"body":{"tags":["a b","c+d"]}}),
            Duration::from_secs(30),
            |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
        )
        .await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(api.receipts.lock()[0]["body"], "tags=a+b%2Cc%2Bd");
    let descriptor = rt.descriptor(&binding).unwrap();
    let ops = descriptor["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 3);
    let constrained = ops.iter().find(|op| op["id"] == "constrained").unwrap();
    assert_eq!(constrained["can_change"], false);
    assert!(constrained["unsupported_reason"]
        .as_str()
        .unwrap()
        .contains("minItems"));
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the existing synced Python environment; use --include-ignored"]
async fn real_standalone_root_and_delegated_graphs_share_native_file_approval_and_wire_bytes() {
    use crate::commands::{custom_integrations as commands, AppState};
    let api = api().await;
    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("sessions.db");
    let mut state = AppState::new(crate::db::open_and_migrate(&db_path).unwrap(), db_path);
    let (rt, vault, envelope) = setup();
    // Use one app database/vault and its native file store across picker and run IPC.
    state.db = rt.db.clone();
    state.vault = vault;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let python = root.join("sidecar/.venv/bin/python");
    let fixture = root.join("sidecar/tests/fixtures/issue_32_sidecar.py");
    assert!(python.is_file() && fixture.is_file());
    eprintln!(
        "Issue32 native manifest={} fixture={}",
        env!("CARGO_MANIFEST_DIR"),
        fixture.display()
    );
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        python.to_string_lossy().into_owned(),
        vec!["-I".into(), fixture.to_string_lossy().into_owned()],
    ));
    let runtime = commands::runtime(&state).unwrap();
    let draft = document(
        &api.origin,
        json!({"/upload":{"get":{"operationId":"upload","requestBody":{"required":true,"content":{"multipart/form-data":{"schema":{"type":"object","required":["attachment"],"properties":{"attachment":{"type":"string","format":"binary"},"note":{"type":"string"}}}}}}}}}),
    );
    let (id, _binding) = activate(&runtime, &envelope, draft, json!(["health", "upload"])).await;
    runtime.set_availability(&id, true, Some(true)).unwrap();
    let path = directory.path().join("fixture.bin");
    std::fs::write(&path, b"file\0bytes\xff").unwrap();
    runtime.stage_selected_file(&id, &path).unwrap();
    let state = Arc::new(state);
    for mode in ["standalone", "root", "delegated"] {
        for approve in [false, true] {
            api.receipts.lock().clear();
            let previews = Arc::new(Mutex::new(Vec::new()));
            let events = Arc::new(Mutex::new(Vec::new()));
            let (shown, captured, decider, received) = (
                previews.clone(),
                events.clone(),
                state.clone(),
                api.receipts.clone(),
            );
            let channel = tauri::ipc::Channel::new(move |body| {
                let tauri::ipc::InvokeResponseBody::Json(text) = body else {
                    panic!("Expected JSON event")
                };
                let event: Value = serde_json::from_str(&text).unwrap();
                if event["type"] == "custom_integration_approval_request" {
                    assert!(
                        received.lock().is_empty(),
                        "No file bytes before this exact native gate"
                    );
                    let request = &event["request"];
                    assert_eq!(request["method"], "GET");
                    assert_eq!(request["files"][0]["filename"], "fixture.bin");
                    let request_id = request["request_id"].as_str().unwrap();
                    commands::resolve_change(&decider, request_id, approve).unwrap();
                    assert!(commands::resolve_change(&decider, request_id, true).is_err());
                    shown.lock().push(request.clone());
                }
                captured.lock().push(event);
                Ok(())
            });
            commands::run(
                &state,
                if mode == "standalone" {
                    &id
                } else {
                    "network-architect"
                },
                mode.into(),
                vec![],
                &uuid::Uuid::new_v4().to_string(),
                Some("issue32-native"),
                true,
                channel,
            )
            .await
            .unwrap();
            assert_eq!(previews.lock().len(), 1, "{mode}: {:?}", events.lock());
            assert_eq!(api.receipts.lock().len(), usize::from(approve));
            if approve {
                let receipt = api.receipts.lock()[0].clone();
                assert!(receipt["body"].as_str().unwrap().contains("review this"));
                assert!(receipt["bytes"]
                    .as_array()
                    .unwrap()
                    .windows(11)
                    .any(|bytes| bytes
                        == json!([102, 105, 108, 101, 0, 98, 121, 116, 101, 115, 255])
                            .as_array()
                            .unwrap()));
            }
            assert!(
                events.lock().iter().any(|event| event["type"] == "final"),
                "{mode}: {:?}",
                events.lock()
            );
            assert!(!serde_json::to_string(&*events.lock())
                .unwrap()
                .contains("fixture-password"));
        }
    }
    state.agent.stop();
}
#[tokio::test]
async fn non_json_results_are_bounded_inert_scoped_and_write_decode_errors_are_uncertain() {
    let api = api().await;
    let (rt, vault, envelope) = setup();
    let draft = document(
        &api.origin,
        json!({"/result":{"get":{"operationId":"result","responses":{"200":{"description":"data","content":{"text/plain":{},"application/xml":{},"application/octet-stream":{}}}}}},"/write":{"post":{"operationId":"write"}}}),
    );
    let (id, binding) = activate(&rt, &envelope, draft.clone(), json!(["health", "result"])).await;
    let (other, _) = activate(&rt, &envelope, draft, json!(["health", "result"])).await;
    api.receipts.lock().clear();
    for literal in [
        json!(42),
        json!("literal"),
        json!({"type":"binary","handle_id":"native-result-forged"}),
    ] {
        *api.response.lock() = (
            "application/json".into(),
            serde_json::to_vec(&literal).unwrap(),
        );
        assert_eq!(
            rt.read(&binding, "result", json!({})).await.unwrap(),
            literal
        );
    }
    assert!(rt.response_content(&id, "native-result-forged").is_err());
    *api.response.lock() = (
        "text/plain; charset=utf-8".into(),
        b"<script>fixture-password</script>".to_vec(),
    );
    assert_eq!(
        rt.read(&binding, "result", json!({})).await.unwrap(),
        json!({"type":"text","content_type":"text/plain","text":"<script>[REDACTED]</script>"})
    );
    *api.response.lock() = (
        "application/xml".into(),
        b"<!DOCTYPE x SYSTEM 'file:///etc/passwd'><x/>".to_vec(),
    );
    let xml = rt.read(&binding, "result", json!({})).await.unwrap();
    assert_eq!(xml["type"], "xml");
    assert!(xml["text"].as_str().unwrap().contains("file:///etc/passwd"));
    *api.response.lock() = (
        "application/octet-stream".into(),
        b"\xff\0fixture-password".to_vec(),
    );
    let result = rt.read(&binding, "result", json!({})).await.unwrap();
    assert_eq!(result["type"], "binary");
    assert_eq!(result["size"], 18);
    assert!(!result.to_string().contains("fixture-password"));
    assert!(result.get("base64").is_none());
    let handle = result["handle_id"].as_str().unwrap();
    assert!(rt.response_content(&other, handle).is_err());
    assert_eq!(
        rt.response_content(&id, handle).unwrap()["base64"],
        "/wBmaXh0dXJlLXBhc3N3b3Jk"
    );
    for (kind, bytes) in [
        ("text/plain", vec![b'x'; 1024 * 1024 + 1]),
        ("application/json", b"not JSON".to_vec()),
        ("text/plain", vec![255]),
    ] {
        *api.response.lock() = (kind.into(), bytes);
        let before = api.receipts.lock().len();
        let error = rt
            .request_change(
                &binding,
                "write",
                json!({}),
                Duration::from_secs(30),
                |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
            )
            .await
            .unwrap_err();
        assert!(
            error.contains("uncertain") && error.contains("No automatic retry"),
            "{error}"
        );
        assert_eq!(api.receipts.lock().len(), before + 1);
    }
    vault.lock.lock(&envelope);
    assert!(rt.response_content(&id, handle).is_err());
}
#[tokio::test]
async fn native_selected_multipart_is_reviewed_exactly_and_changed_or_foreign_handles_send_nothing()
{
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let draft = document(
        &api.origin,
        json!({"/upload":{"get":{"operationId":"upload","requestBody":{"required":true,"content":{"multipart/form-data":{"schema":{"type":"object","required":["attachment"],"properties":{"attachment":{"type":"string","format":"binary"},"note":{"type":"string"}}}}}}}}}),
    );
    let (id, binding) = activate(&rt, &envelope, draft.clone(), json!(["health", "upload"])).await;
    let (other, other_binding) = activate(&rt, &envelope, draft, json!(["health", "upload"])).await;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("fixture.bin");
    std::fs::write(&path, b"file\0bytes\xff").unwrap();
    let handle = rt.stage_selected_file(&id, &path).unwrap();
    assert_eq!(handle.size, 11);
    assert_eq!(rt.list_files(&id).unwrap().len(), 1);
    assert!(rt.list_files(&other).unwrap().is_empty());
    let args = json!({"body":{"attachment":{"file_handle":handle.id},"note":"review this"}});
    api.receipts.lock().clear();
    assert!(rt.read(&binding, "upload", args.clone()).await.is_err());
    assert!(api.receipts.lock().is_empty());
    let result = rt
        .request_change(
            &binding,
            "upload",
            args.clone(),
            Duration::from_secs(30),
            |preview| async move {
                assert_eq!(preview.files[0].filename, "fixture.bin");
                assert!(!preview
                    .serialized_body
                    .to_string()
                    .contains("file\\u0000bytes"));
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await;
    assert!(result.is_ok(), "{result:?}");
    let receipt = api.receipts.lock()[0].clone();
    let content_type = receipt["headers"]["content-type"].as_str().unwrap();
    let boundary = content_type
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap();
    let mut expected=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"attachment\"; filename=\"fixture.bin\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
    expected.extend_from_slice(b"file\0bytes\xff");
    expected.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\nreview this\r\n--{boundary}--\r\n").as_bytes());
    assert_eq!(receipt["bytes"], json!(expected));
    api.receipts.lock().clear();
    assert!(rt
        .request_change(
            &other_binding,
            "upload",
            args.clone(),
            Duration::from_secs(30),
            |_| async { panic!("Foreign handle cannot reach approval") }
        )
        .await
        .is_err());
    for bad in [
        json!({"body":{"attachment":"/etc/passwd"}}),
        json!({"body":{"attachment":{"file_handle":"forged"}}}),
        json!({"body":{"attachment":{"file_handle":handle.id,"approved":true}}}),
    ] {
        assert!(rt
            .request_change(
                &binding,
                "upload",
                bad,
                Duration::from_secs(30),
                |_| async { panic!("Invalid file input cannot reach approval") }
            )
            .await
            .is_err());
    }
    let denied = rt
        .request_change(
            &binding,
            "upload",
            args.clone(),
            Duration::from_secs(30),
            |_| async { Ok(ApprovalDecision::Reject) },
        )
        .await;
    assert!(denied.is_err());
    let changed = rt
        .request_change(
            &binding,
            "upload",
            args,
            Duration::from_secs(30),
            |_| async {
                std::fs::write(&path, b"different!").unwrap();
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await;
    assert!(changed.is_err());
    assert!(api.receipts.lock().is_empty());
    std::fs::write(&path, vec![0; 256 * 1024 + 1]).unwrap();
    assert!(rt
        .stage_selected_file(&id, &path)
        .unwrap_err()
        .contains("256 KiB"));
    std::fs::write(&path, vec![0; 256 * 1024]).unwrap();
    let limit = rt.stage_selected_file(&id, &path).unwrap();
    let too_large = rt
        .request_change(
            &binding,
            "upload",
            json!({"body":{"attachment":{"file_handle":limit.id}}}),
            Duration::from_secs(30),
            |_| async { panic!("Multipart framing overflow cannot reach approval") },
        )
        .await
        .unwrap_err();
    assert!(too_large.contains("256 KiB"));
    assert!(api.receipts.lock().is_empty());
    std::fs::write(&path, b"small").unwrap();
    for _ in 0..6 {
        rt.stage_selected_file(&id, &path).unwrap();
    }
    assert_eq!(rt.list_files(&id).unwrap().len(), 8);
    assert!(rt.stage_selected_file(&id, &path).is_err());
    rt.remove_file(&id, &handle.id).unwrap();
    assert!(rt.stage_selected_file(&id, &path).is_ok());
}
#[tokio::test]
async fn documented_form_body_and_json_media_are_frozen_for_exact_native_decisions() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let draft = document(
        &api.origin,
        json!({"/submit":{"post":{"operationId":"submit","requestBody":{"required":true,"content":{
            "application/x-www-form-urlencoded":{"schema":{"type":"object","required":["name"],"properties":{"name":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}}}}},
            "application/json":{"schema":{"type":"object","properties":{"name":{"type":"string"}}}}
        }}}}}),
    );
    let (_id, binding) = activate(&rt, &envelope, draft, json!(["health"])).await;
    api.receipts.lock().clear();
    let args = json!({"content_type":"application/x-www-form-urlencoded","body":{"name":"a b&c","tags":["red blue","x+y"]}});
    let denied = rt
        .request_change(
            &binding,
            "submit",
            args.clone(),
            Duration::from_secs(30),
            |_| async { Ok(ApprovalDecision::Reject) },
        )
        .await;
    assert!(denied.is_err());
    assert!(api.receipts.lock().is_empty());
    let result = rt
        .request_change(
            &binding,
            "submit",
            args,
            Duration::from_secs(30),
            |preview| async move {
                assert_eq!(
                    preview.body,
                    json!({"name":"a b&c","tags":["red blue","x+y"]})
                );
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await;
    assert!(result.is_ok(), "{result:?}");
    let receipt = api.receipts.lock()[0].clone();
    assert_eq!(
        receipt["headers"]["content-type"],
        "application/x-www-form-urlencoded"
    );
    assert_eq!(receipt["body"], "name=a+b%26c&tags=red+blue&tags=x%2By");
    assert!(rt
        .request_change(
            &binding,
            "submit",
            json!({"content_type":"text/plain","body":{}}),
            Duration::from_secs(30),
            |_| async { panic!("Unsupported media cannot reach approval") }
        )
        .await
        .is_err());
    assert_eq!(api.receipts.lock().len(), 1);
}
#[tokio::test]
async fn documented_path_query_and_header_arrays_reach_the_wire_without_authority_escape() {
    let api = api().await;
    let (rt, _vault, envelope) = setup();
    let draft = document(
        &api.origin,
        json!({"/items/{name}":{"get":{"operationId":"lookup","parameters":[
            {"in":"path","name":"name","required":true,"schema":{"type":"string"}},
            {"in":"query","name":"tag","style":"form","explode":true,"schema":{"type":"array","items":{"type":"string"}}},
            {"in":"query","name":"ids","style":"form","explode":false,"schema":{"type":"array","items":{"type":"integer"}}},
            {"in":"header","name":"X-Labels","style":"simple","schema":{"type":"array","items":{"type":"string"}}}
        ]}}}),
    );
    let (_id, binding) = activate(&rt, &envelope, draft, json!(["health", "lookup"])).await;
    api.receipts.lock().clear();
    let result=rt.read(&binding,"lookup",json!({"path":{"name":"a/b ?#"},"query":{"tag":["red blue","a&b"],"ids":[1,2]},"headers":{"X-Labels":["blue","green"]}})).await;
    assert!(result.is_ok(), "{result:?}");
    let receipts = api.receipts.lock().clone();
    assert_eq!(receipts.len(), 1);
    assert_eq!(
        receipts[0]["target"],
        "/items/a%2Fb%20%3F%23?tag=red%20blue&tag=a%26b&ids=1,2"
    );
    assert_eq!(receipts[0]["headers"]["x-labels"], "blue,green");
    let expected_url = format!(
        "{}/items/a%2Fb%20%3F%23?tag=red%20blue&tag=a%26b&ids=1,2",
        api.origin
    );
    assert!(rt.request_change(&binding,"lookup",json!({"path":{"name":"a/b ?#"},"query":{"tag":["red blue","a&b"],"ids":[1,2]},"headers":{"X-Labels":["blue","green"]}}),Duration::from_secs(30),|preview|async move {
        assert_eq!(preview.query["tag"],json!(["red blue","a&b"]));
        assert_eq!(preview.url,expected_url);
        Ok(ApprovalDecision::Reject)
    }).await.is_err());
    for args in [
        json!({"path":{"name":".."}}),
        json!({"path":{"name":"x"},"query":{"unknown":"x"}}),
        json!({"path":{"name":"x"},"headers":{"Host":"evil"}}),
        json!({"path":{"name":"x"},"approved":true}),
    ] {
        assert!(rt.read(&binding, "lookup", args).await.is_err());
    }
    assert_eq!(api.receipts.lock().len(), 1);
}
