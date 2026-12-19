use super::*;
use crate::{
    commands::custom_integrations::custom_integrations_import, vault::InMemoryKeyringStore,
};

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

fn source(paths: Value) -> Value {
    json!({"openapi":"3.1.0","info":{"title":"All APIs","version":"7"},
        "servers":[{"url":"https://api.example.test/v1"}],
        "components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},
        "security":[{"login":[]}],"paths":paths})
}

#[test]
fn identical_inbound_and_outbound_contracts_are_never_reconciled_into_one_operation() {
    let mut document = source(json!({"/health":{"get":{}}}));
    document["webhooks"] = json!({"/health":{"get":{}}});
    let built = custom_integrations_import(vec![
        json!({"name":"directions.json","text":document.to_string()}),
    ])
    .unwrap();
    let draft = &built["definition"];
    let operations = draft["operations"].as_array().unwrap();
    assert_eq!(
        operations.len(),
        2,
        "inbound and outbound operations are distinct documented contracts"
    );
    assert_eq!(draft["coverage"]["known_operations"], 2);
    assert_eq!(draft["coverage"]["complete"], true);
    assert_eq!(
        operations
            .iter()
            .filter(|op| op["operation_kind"] == "outbound")
            .count(),
        1
    );
    let inbound = operations
        .iter()
        .find(|op| op["operation_kind"] == "inbound")
        .unwrap();
    assert!(inbound["unsupported_reason"]
        .as_str()
        .unwrap()
        .contains("inbound"));
    assert!(inbound["source_evidence"][0]["pointer"]
        .as_str()
        .unwrap()
        .starts_with("/webhooks/"));
    assert!(!runtime().save(None, draft.clone()).unwrap().enabled);
}

fn configured_native_runtime(mut draft: Value) -> (Runtime, String) {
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
            "Review regression",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Review regression",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let mut reviewed = Vec::new();
    for op in draft["operations"].as_array_mut().unwrap() {
        if op["method"] == "GET" && op["unsupported_reason"].is_null() {
            op["read_only"] = json!(true);
            reviewed.push(op["id"].clone());
        }
    }
    let rt = Runtime::new(db, vault).unwrap();
    let id = rt.save(None, draft).unwrap().id;
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":reviewed}),
        json!({"username":"fixture","password":"synthetic-native-password"}),
    )
    .unwrap();
    (rt, id)
}

#[tokio::test]
async fn outbound_conflicts_use_canonical_destination_not_relative_path_or_inbound_routes() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let receipts = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut origins = Vec::new();
    let mut workers = Vec::new();
    for _ in 0..2 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        origins.push(format!("http://{}", listener.local_addr().unwrap()));
        let recorded = receipts.clone();
        workers.push(tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = [0; 8192];
                let n = socket.read(&mut bytes).await.unwrap();
                recorded.lock().push(String::from_utf8_lossy(&bytes[..n]).into_owned());
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
            }
        }));
    }
    let documents = [
        ("one", &origins[0], "v1"),
        ("two", &origins[1], "v2"),
        ("three", &origins[0], "v3"),
    ]
    .into_iter()
    .map(|(name, origin, base)| {
        let mut document = source(json!({"/health":{"get":{"operationId":name}}}));
        document["servers"] = json!([{"url":format!("{origin}/{base}")}]);
        if name == "one" {
            document["webhooks"] = json!({"/health":{"get":{"operationId":"inbound"}}});
        }
        json!({"name":format!("{name}.json"),"text":document.to_string()})
    })
    .collect::<Vec<_>>();
    let built = custom_integrations_import(documents.clone()).unwrap();
    let draft = &built["definition"];
    assert_eq!(draft["coverage"]["known_operations"], 4);
    assert_eq!(draft["coverage"]["unsupported_operations"],1,"different origins/base paths are not conflicting requests; inbound routes cannot block outbound reads");
    assert!(draft["test_operation"].is_string());
    let (rt, id) = configured_native_runtime(draft.clone());
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    assert_eq!(
        rt.protected_origins().unwrap(),
        origins.iter().cloned().collect::<HashSet<_>>()
    );
    let binding = rt.bind(&id).unwrap();
    for name in ["one", "two", "three"] {
        assert_eq!(
            rt.read(&binding, name, json!({})).await.unwrap(),
            json!({"ok":true})
        );
    }
    assert!(rt
        .request_change(
            &binding,
            "inbound",
            json!({}),
            Duration::from_secs(30),
            |_| async { panic!("inbound requests cannot reach approval") }
        )
        .await
        .is_err());
    assert_eq!(receipts.lock().len(), 4);
    for path in ["/v1/health", "/v2/health", "/v3/health"] {
        assert!(receipts
            .lock()
            .iter()
            .any(|request| request.starts_with(&format!("GET {path} HTTP/1.1"))));
    }
    assert!(receipts
        .lock()
        .iter()
        .all(|request| request.to_lowercase().contains("authorization: basic ")));
    let mut conflicting = documents;
    let mut other = source(
        json!({"/v1/health":{"get":{"operationId":"conflict","summary":"different contract and relative path, same canonical target"}}}),
    );
    other["servers"] = json!([{"url":format!("{}/",origins[0])}]);
    conflicting.push(json!({"name":"conflict.json","text":other.to_string()}));
    let conflicting = custom_integrations_import(conflicting).unwrap();
    let operations = conflicting["definition"]["operations"].as_array().unwrap();
    for name in ["one", "conflict"] {
        assert!(
            operations.iter().find(|op| op["id"] == name).unwrap()["unsupported_reason"]
                .as_str()
                .unwrap()
                .contains("Conflicting")
        );
    }
    for name in ["two", "three"] {
        assert!(
            operations.iter().find(|op| op["id"] == name).unwrap()["unsupported_reason"].is_null()
        );
    }
    for worker in workers {
        worker.abort();
    }
}

#[tokio::test]
async fn reference_like_literal_payloads_remain_data_while_real_schema_and_example_refs_resolve() {
    use axum::{
        body::Bytes,
        http::{HeaderMap, Method},
        Json, Router,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let receipts = Arc::new(Mutex::new(Vec::<Value>::new()));
    let observed = receipts.clone();
    let worker = tokio::spawn(async move {
        axum::serve(listener,Router::new().fallback(move |method:Method,headers:HeaderMap,body:Bytes| {
            let observed = observed.clone();
            async move {
                assert!(headers["authorization"].to_str().unwrap().starts_with("Basic "));
                observed.lock().push(json!({"method":method.as_str(),"body":if body.is_empty() { Value::Null } else { serde_json::from_slice::<Value>(&body).unwrap() }}));
                Json(json!({"ok":true}))
            }
        })).await.unwrap();
    });
    let literal = json!({"$ref":"https://example.test/resources/123","nested":{"$ref":"#/info/title"},"example":{"$ref":"#/components/schemas/Text"}});
    let mut document = source(
        json!({"/health":{"get":{"operationId":"health"}},"/things":{"post":{"operationId":"create"}}}),
    );
    document["servers"] = json!([{"url":origin,"x-data":literal}]);
    document["components"]["schemas"] = json!({"Text":{"type":"string"}});
    document["components"]["examples"] =
        json!({"Shared":{"summary":"a real Example Object reference target","value":literal}});
    let response_schema = json!({
        "type":"object","properties":{"$ref":{"$ref":"#/components/schemas/Text"},"example":{"$ref":"#/components/schemas/Text"}},
        "example":literal,"examples":[literal],"default":literal,"enum":[literal],"const":literal,"x-data":literal
    });
    let media = json!({"schema":response_schema,"example":literal,"examples":{"inline":{"value":literal},"fromReference":{"$ref":"#/components/examples/Shared"}},"x-data":literal});
    document["paths"]["/health"]["get"]["responses"] =
        json!({"200":{"content":{"application/json":media}}});
    document["paths"]["/health"]["get"]["x-data"] = literal.clone();
    let request_schema = json!({"type":"object","properties":{"$ref":{"$ref":"#/components/schemas/Text"},"example":{"$ref":"#/components/schemas/Text"},"literalEnum":{"type":"object","enum":[literal],"default":literal}},"example":literal,"examples":[literal],"default":literal,"x-data":literal});
    document["paths"]["/things"]["post"]["requestBody"] = json!({"content":{"application/json":{"schema":request_schema,"example":literal,"examples":{"fromReference":{"$ref":"#/components/examples/Shared"}}}}});
    let built = custom_integrations_import(vec![
        json!({"name":"literals.json","text":document.to_string()}),
    ])
    .unwrap();
    let draft = &built["definition"];
    assert_eq!(draft["coverage"]["complete"],true,"reference-shaped examples/extensions are literal data, not fetch/resolution instructions: {}",draft["warnings"]);
    assert_eq!(draft["coverage"]["unsupported_operations"], 0);
    let ops = draft["operations"].as_array().unwrap();
    let health = ops.iter().find(|op| op["id"] == "health").unwrap();
    let actual_media =
        &health["documented_contract"]["responses"]["200"]["content"]["application/json"];
    for key in ["example", "default", "const", "x-data"] {
        assert_eq!(
            actual_media["schema"][key], literal,
            "schema {key} must remain literal"
        );
    }
    for key in ["examples", "enum"] {
        assert_eq!(actual_media["schema"][key], json!([literal]));
    }
    assert_eq!(actual_media["example"], literal);
    assert_eq!(actual_media["x-data"], literal);
    assert_eq!(actual_media["examples"]["inline"]["value"], literal);
    assert_eq!(actual_media["examples"]["fromReference"]["value"], literal);
    assert_eq!(
        actual_media["schema"]["properties"]["$ref"],
        json!({"type":"string"})
    );
    assert_eq!(
        actual_media["schema"]["properties"]["example"],
        json!({"type":"string"})
    );
    let (rt, id) = configured_native_runtime(draft.clone());
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    let body = json!({"$ref":"https://example.test/resources/123","example":"literal user payload","literalEnum":literal});
    rt.request_change(
        &binding,
        "create",
        json!({"body":body}),
        Duration::from_secs(30),
        |_| async { Ok(crate::commands::ApprovalDecision::Run(Value::Null)) },
    )
    .await
    .unwrap();
    assert_eq!(
        receipts.lock().len(),
        2,
        "only explicit native test and approved POST reach HTTP"
    );
    assert_eq!(receipts.lock()[1], json!({"method":"POST","body":body}));
    worker.abort();
}

#[test]
fn wrong_kind_reference_targets_report_incomplete_coverage_but_boolean_schemas_keep_their_kind() {
    for target in [
        json!("not a path item"),
        json!([{"get":{"operationId":"hidden"}}]),
        Value::Null,
        json!(false),
    ] {
        let mut document = source(
            json!({"/health":{"get":{"operationId":"health"}},"/hidden":{"$ref":"#/components/pathItems/Wrong"}}),
        );
        document["components"]["pathItems"] = json!({"Wrong":target});
        let built = custom_integrations_import(vec![
            json!({"name":"wrong-kind.json","text":document.to_string()}),
        ])
        .unwrap();
        let draft = &built["definition"];
        assert_eq!(
            draft["coverage"]["complete"], false,
            "a non-object path-item reference target must not disappear silently: {target}"
        );
        assert_eq!(draft["coverage"]["known_operations"], 1);
        assert!(draft["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |warning| warning.as_str().unwrap().contains("reference target")
                    && warning.as_str().unwrap().contains("object")
            ));
        let saved = runtime().save(None, draft.clone()).unwrap();
        assert!(!saved.enabled && saved.active.is_none());
    }
    for boolean in [true, false] {
        let mut document = source(
            json!({"/health":{"get":{"operationId":"health"}},"/boolean":{"post":{"operationId":"booleanSchema","requestBody":{"content":{"application/json":{"schema":{"$ref":"#/components/schemas/Boolean"}}}}}}}),
        );
        document["components"]["schemas"] = json!({"Boolean":boolean});
        let draft = import_openapi(&document.to_string()).unwrap();
        assert_eq!(
            draft["coverage"]["complete"], true,
            "OpenAPI3.1 boolean schemas are valid reference targets, not missing object contracts"
        );
        let operation = draft["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == "booleanSchema")
            .unwrap();
        assert_eq!(
            operation["request_body"]["content"]["application/json"]["schema"],
            json!(boolean)
        );
        assert!(operation["unsupported_reason"].as_str().unwrap().contains("Unsupported JSON schema"),"unimplemented execution must be explicit, without pretending the reference is unresolved");
    }
}

#[test]
fn supplied_sources_reconcile_all_operations_duplicates_conflicts_and_original_ids() {
    let first = source(
        json!({"/devices":{"get":{"operationId":"same"}},"/admin":{"delete":{"operationId":"reset"}}}),
    );
    let second = source(
        json!({"/devices":{"get":{"operationId":"same"}},"/other":{"post":{"operationId":"same"}},"/admin":{"delete":{"operationId":"reset","summary":"different contract"}}}),
    );
    let built = custom_integrations_import(vec![
        json!({"name":"one.json","text":first.to_string()}),
        json!({"name":"two.yaml","text":second.to_string()}),
    ])
    .unwrap();
    let draft = &built["definition"];
    let operations = draft["operations"].as_array().unwrap();
    assert_eq!(
        operations.len(),
        4,
        "identical routes merge evidence, conflicting routes remain visible"
    );
    assert_eq!(draft["coverage"]["source_count"], 2);
    assert_eq!(draft["coverage"]["complete"], true);
    assert_eq!(draft["coverage"]["unsupported_operations"], 2);
    let devices = operations
        .iter()
        .find(|op| op["path"] == "/devices")
        .unwrap();
    assert_eq!(devices["source_evidence"].as_array().unwrap().len(), 2);
    let ids: HashSet<_> = operations
        .iter()
        .map(|op| op["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(
        operations
            .iter()
            .filter(|op| op["documented_id"] == "same")
            .count(),
        2
    );
    assert!(operations
        .iter()
        .filter(|op| op["path"] == "/admin")
        .all(|op| op["unsupported_reason"]
            .as_str()
            .unwrap()
            .contains("Conflicting")));
    assert!(draft["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("Duplicate")));
    let repeated = custom_integrations_import(vec![
        json!({"name":"one.json","text":first.to_string()}),
        json!({"name":"two.yaml","text":second.to_string()}),
    ])
    .unwrap();
    assert_eq!(*draft, repeated["definition"]);
    assert!(!runtime().save(None, draft.clone()).unwrap().enabled);
}

#[test]
fn local_references_and_inherited_overrides_preserve_contracts_without_guessing_unknowns() {
    let mut document = source(json!({
        "/via-ref":{"$ref":"#/components/pathItems/Item"},
        "/external":{"$ref":"other.yaml#/paths/~1admin"},
        "/cycle":{"post":{"operationId":"cycle","requestBody":{"$ref":"#/components/requestBodies/Loop"}}},
        "/unknown-auth":{"get":{"operationId":"unknown","security":[{"other":[]}]}},
        "/parameterized":{"parameters":[{"in":"query","name":"q","required":false,"schema":{"type":"string"}}],"get":{"operationId":"query","parameters":[{"in":"query","name":"q","required":true,"schema":{"type":"integer"}}]}}
    }));
    document["components"]["pathItems"] = json!({
        "Item": {
            "servers":[{"url":"https://override.example.test/v2"}],
            "get": {
                "operationId":"referenced", "security":[{"login":[]}],
                "responses":{"200":{"content":{"application/json":{"schema":{"$ref":"#/components/schemas/Device"}}}}}
            }
        }
    });
    document["components"]["schemas"] = json!({"Device":{"type":"object"}});
    document["components"]["requestBodies"] =
        json!({"Loop":{"$ref":"#/components/requestBodies/Loop"}});
    let result = custom_integrations_import(vec![
        json!({"name":"refs.json","text":document.to_string()}),
    ])
    .unwrap();
    let draft = &result["definition"];
    assert_eq!(draft["coverage"]["complete"], false);
    let ops = draft["operations"].as_array().unwrap();
    assert_eq!(
        ops.len(),
        4,
        "resolvable path-item operations cannot disappear"
    );
    let referenced = ops.iter().find(|op| op["id"] == "referenced").unwrap();
    assert_eq!(
        referenced["effective_servers"][0]["url"],
        "https://override.example.test/v2"
    );
    assert_eq!(referenced["effective_security"], json!([{"login":[]}]));
    assert_eq!(
        referenced["media_types"]["response"],
        json!(["application/json"])
    );
    assert!(referenced["source_evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["pointer"] == "/components/pathItems/Item"));
    let query = ops.iter().find(|op| op["id"] == "query").unwrap();
    assert_eq!(query["parameters"].as_array().unwrap().len(), 1);
    assert_eq!(query["parameters"][0]["required"], true);
    assert_eq!(query["parameters"][0]["schema"]["type"], "integer");
    assert!(ops
        .iter()
        .filter(|op| op["id"] == "cycle" || op["id"] == "unknown")
        .all(|op| op["unsupported_reason"].is_string()));
    let warnings = draft["warnings"].to_string();
    assert!(warnings.contains("external") && warnings.contains("yclic"));
    let rt = runtime();
    let saved = rt.save(None, draft.clone()).unwrap();
    assert!(!saved.enabled);
    assert!(rt.activate(&saved.id).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar environment; run with --include-ignored"]
async fn per_operation_native_routes_survive_incomplete_drafts_and_exclude_builtin_transport() {
    use crate::commands::{ai::ReactEvent, AppState};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let receipts = Arc::new(Mutex::new(Vec::new()));
    let observed = receipts.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = [0; 8192];
            let n = socket.read(&mut bytes).await.unwrap();
            observed
                .lock()
                .push(String::from_utf8_lossy(&bytes[..n]).to_string());
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
        }
    });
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
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        root.join("sidecar/.venv/bin/python")
            .to_string_lossy()
            .into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_25_sidecar.py")
                .to_string_lossy()
                .into_owned(),
            "--grafana-origin".into(),
            origin.clone(),
        ],
    ));
    let envelope = state
        .vault
        .store
        .create_envelope(
            &state.db.lock(),
            "Importer",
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
            "Importer",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let mut document = source(json!({
        "/health":{"get":{"operationId":"health","servers":[{"url":origin}],"security":[{"login":[]}]}},
        "/admin":{"delete":{"operationId":"admin","servers":[{"url":origin}],"security":[{"unknown":[]}]}},
        "/xml":{"post":{"operationId":"xml","requestBody":{"content":{"application/xml":{"schema":{"type":"string"}}}}}}
    }));
    let mut draft = import_openapi(&document.to_string()).unwrap();
    let saved = rt.save(None, draft.clone()).unwrap();
    assert!(
        receipts.lock().is_empty(),
        "import/save has no transport authority"
    );
    for op in draft["operations"].as_array_mut().unwrap() {
        if op["id"] == "health" {
            op["read_only"] = json!(true);
        }
    }
    let id = rt.save(Some(saved.id), draft.clone()).unwrap().id;
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"]}),
        json!({"username":"fixture","password":"synthetic-native-password"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    rt.set_availability(&id, true, Some(true)).unwrap();
    let binding = rt.bind(&id).unwrap();
    assert!(rt
        .request_change(
            &binding,
            "admin",
            json!({}),
            Duration::from_secs(30),
            |_| async { panic!("unknown security cannot reach approval") }
        )
        .await
        .is_err());
    assert!(rt
        .request_change(
            &binding,
            "xml",
            json!({}),
            Duration::from_secs(30),
            |_| async { panic!("unsupported media cannot reach approval") }
        )
        .await
        .is_err());
    document["servers"] = json!([{"url":"https://{tenant}.example.test"}]);
    document["paths"]["/unresolved"] = json!({"$ref":"missing.yaml#/paths/~1hidden"});
    let incomplete = import_openapi(&document.to_string()).unwrap();
    assert_eq!(incomplete["coverage"]["complete"], false);
    let updated = rt.save(Some(id.clone()), incomplete).unwrap();
    assert_eq!(updated.active, Some(draft));
    assert!(rt.activate(&id).is_err());
    rt.read(&binding, "health", json!({})).await.unwrap();
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let events = captured.clone();
    let channel = tauri::ipc::Channel::<ReactEvent>::new(move |body| {
        let tauri::ipc::InvokeResponseBody::Json(text) = body else {
            panic!("expected event")
        };
        events.lock().push(serde_json::from_str(&text).unwrap());
        Ok(())
    });
    let result = crate::commands::custom_integrations::run(
        &state,
        "network-architect",
        "issue25 builtin mixed".into(),
        vec![],
        &uuid::Uuid::new_v4().to_string(),
        Some("import-26"),
        true,
        channel,
    )
    .await;
    state.agent.stop();
    server.abort();
    assert!(
        result.is_ok(),
        "inactive unresolved draft must not break the native root: {result:?}"
    );
    let events = captured.lock();
    assert!(events.iter().any(|event| event["type"] == "final"));
    assert_eq!(
        receipts.lock().len(),
        3,
        "only native connection test/read/delegated read may arrive; no built-in bypass"
    );
    assert!(receipts
        .lock()
        .iter()
        .all(|request| request.starts_with("GET /health ")
            && request.to_lowercase().contains("authorization: basic ")));
}

#[test]
fn callback_and_webhook_operations_remain_visible_as_unsupported_inbound_contracts() {
    let mut document = source(json!({
        "/subscribe": {
            "post": {
                "operationId":"subscribe",
                "callbacks": {
                    "event": {
                        "{$request.body#/callbackUrl}": {
                            "post": {
                                "operationId":"eventCallback",
                                "requestBody":{"content":{"application/json":{"schema":{"type":"object"}}}}
                            }
                        }
                    }
                }
            }
        }
    }));
    document["webhooks"] = json!({"newDevice":{"post":{"operationId":"newDevice","responses":{"200":{"description":"ack"}}}}});
    let draft = import_openapi(&document.to_string()).unwrap();
    let ops = draft["operations"].as_array().unwrap();
    assert_eq!(
        ops.len(),
        3,
        "ALL documented operations includes callback/webhook inventories"
    );
    assert_eq!(draft["coverage"]["complete"], true);
    for name in ["eventCallback", "newDevice"] {
        let operation = ops.iter().find(|op| op["id"] == name).unwrap();
        assert!(operation["unsupported_reason"]
            .as_str()
            .unwrap()
            .contains("inbound"));
        assert_eq!(operation["read_only"], false);
        assert!(operation["source_evidence"][0]["pointer"]
            .as_str()
            .unwrap()
            .contains(if name == "newDevice" {
                "/webhooks/"
            } else {
                "/callbacks/"
            }));
    }
    assert_eq!(draft["coverage"]["unsupported_operations"], 2);
}

#[test]
fn unsupported_response_media_and_unimplemented_schema_constraints_are_not_claimed_executable() {
    let document = source(json!({
        "/xml":{"get":{"operationId":"xmlResponse","responses":{"200":{"content":{"application/xml":{"schema":{"type":"string"}}}}}}},
        "/schema":{"post":{"operationId":"constrained","requestBody":{"content":{"application/json":{"schema":{"type":"string","pattern":"^[a-z]+$"}}}}}},
        "/composed":{"post":{"operationId":"composed","requestBody":{"content":{"application/json":{"schema":{"oneOf":[{"type":"object"},{"type":"string"}]}}}}}},
        "/alternatives":{"get":{"operationId":"alternatives","security":[{"login":[]},{}]}},
        "/missing":{"get":{"operationId":"noAuth","security":[]}},
        "/servers":{"get":{"operationId":"multiServer","servers":[{"url":"https://one.example.test"},{"url":"https://two.example.test"}]}},
        "/health":{"get":{"operationId":"health"}}
    }));
    let draft = import_openapi(&document.to_string()).unwrap();
    let ops = draft["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 7);
    assert_eq!(
        draft["coverage"]["complete"], true,
        "unsupported execution is distinct from incomplete inventory"
    );
    for name in ["constrained", "composed", "multiServer"] {
        let op = ops.iter().find(|op| op["id"] == name).unwrap();
        assert!(
            op["unsupported_reason"].is_string(),
            "{name} was incorrectly claimed supported: {op}"
        );
    }
    for name in ["xmlResponse", "alternatives", "noAuth"] {
        let op = ops.iter().find(|op| op["id"] == name).unwrap();
        assert!(op["unsupported_reason"].is_null());
        assert_eq!(
            op["read_only"], false,
            "supported authentication is not an execution grant"
        );
    }
    assert_eq!(draft["coverage"]["unsupported_operations"], 3);
}

#[test]
fn large_sources_above_legacy_yaml_default_keep_every_operation_and_unrelated_write() {
    let mut paths = serde_json::Map::new();
    for i in 0..650 {
        paths.insert(
            format!("/devices/{i}"),
            json!({"get":{"operationId":format!("device_{i}")}}),
        );
    }
    paths.insert(
        "/unrelated/admin/factory-reset".into(),
        json!({"delete":{"operationId":"factoryReset"}}),
    );
    let mut document = source(Value::Object(paths));
    document["info"]["x-padding"] = json!("literal markdown * is not a YAML alias. ".repeat(8000));
    let text = document.to_string();
    assert!(text.len() > 256 * 1024 && text.len() < 2 * 1024 * 1024);
    let built = custom_integrations_import(vec![json!({"name":"large.json","text":text})]).unwrap();
    let draft = &built["definition"];
    assert_eq!(draft["coverage"]["known_operations"], 651);
    assert_eq!(draft["coverage"]["complete"], true);
    assert_eq!(draft["coverage"]["unsupported_operations"], 0);
    let operations = draft["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 651);
    let actual: HashSet<_> = operations
        .iter()
        .map(|op| op["id"].as_str().unwrap())
        .collect();
    for i in 0..650 {
        assert!(actual.contains(format!("device_{i}").as_str()));
    }
    assert!(actual.contains("factoryReset"));
    assert!(operations.iter().all(|op| op["read_only"] == false));
    assert_eq!(runtime().save(None, draft.clone()).unwrap().draft, *draft);
}

#[test]
fn hostile_and_partial_sources_never_return_complete_looking_truncated_coverage() {
    let valid = source(json!({"/health":{"get":{"operationId":"health"}}})).to_string();
    let duplicate_json = r#"{"openapi":"3.0.3","paths":{},"paths":{"/hidden":{"delete":{}}}}"#;
    let hostile = [
        "openapi: 3.0.3\npaths: {}\npaths: {}".to_owned(),
        duplicate_json.to_owned(),
        "!!python/object/apply:os.system ['echo never-execute']".to_owned(),
        "a: &anchor [1, 2]\nb: *anchor".to_owned(),
        format!("{}0{}", "[".repeat(40), "]".repeat(40)),
        "x".repeat(2 * 1024 * 1024 + 1),
        "openapi: 3.0.3\npaths: {}\n---\npaths: {}".to_owned(),
    ];
    let rt = runtime();
    for text in hostile {
        let error = custom_integrations_import(vec![json!({"name":"hostile.yaml","text":text})])
            .unwrap_err();
        assert!(
            error.contains("incomplete"),
            "rejected input cannot claim complete coverage: {error}"
        );
        let partial = custom_integrations_import(vec![
            json!({"name":"valid.json","text":valid}),
            json!({"name":"hostile.yaml","text":text}),
        ])
        .unwrap();
        assert_eq!(partial["definition"]["coverage"]["complete"], false);
        assert_eq!(partial["definition"]["coverage"]["known_operations"], 1);
        assert_eq!(partial["definition"]["coverage"]["source_count"], 2);
        assert!(partial["reply"].as_str().unwrap().contains("INCOMPLETE"));
        let saved = rt.save(None, partial["definition"].clone()).unwrap();
        assert!(!saved.enabled && saved.active.is_none());
        assert!(rt.activate(&saved.id).is_err());
    }
    assert!(custom_integrations_import(vec![json!({"text":valid}); 17])
        .unwrap_err()
        .contains("incomplete"));
    let url = custom_integrations_import(vec![
        json!({"name":"valid.json","text":valid}),
        json!({"url":"https://do-not-fetch.example.test/api"}),
    ])
    .unwrap();
    assert_eq!(url["definition"]["coverage"]["complete"], false);
    assert!(url["definition"]["warnings"]
        .to_string()
        .contains("URL fetching"));
    let mut missing = source(json!({"/still-documented":{"get":{"operationId":"exists"}}}));
    missing.as_object_mut().unwrap().remove("servers");
    missing.as_object_mut().unwrap().remove("security");
    let saved = rt
        .save(None, import_openapi(&missing.to_string()).unwrap())
        .unwrap();
    assert_eq!(saved.draft["operations"].as_array().unwrap().len(), 1);
    assert!(saved.draft["operations"][0]["unsupported_reason"].is_string());
}

#[test]
fn unnamed_operation_ids_survive_source_renames_and_unrelated_document_edits() {
    let mut document = source(json!({"/health":{"get":{}}}));
    let first =
        custom_integrations_import(vec![json!({"name":"one.json","text":document.to_string()})])
            .unwrap();
    document["info"]["description"] = json!("New prose does not change endpoint identity");
    let second = custom_integrations_import(vec![
        json!({"name":"renamed.yaml","text":document.to_string()}),
    ])
    .unwrap();
    assert_eq!(
        first["definition"]["operations"][0]["id"],
        second["definition"]["operations"][0]["id"]
    );
    assert_ne!(
        first["definition"]["operations"][0]["source_evidence"][0]["hash"],
        second["definition"]["operations"][0]["source_evidence"][0]["hash"]
    );
}

#[test]
fn all_http_methods_and_output_limits_are_reported_without_task_filtering_or_truncation() {
    let document = source(
        json!({"/all":{"get":{},"head":{},"post":{},"put":{},"patch":{},"delete":{},"options":{},"trace":{}}}),
    );
    let draft = import_openapi(&document.to_string()).unwrap();
    assert_eq!(draft["operations"].as_array().unwrap().len(), 8);
    let methods: HashSet<_> = draft["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| op["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        HashSet::from(["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE"])
    );
    assert_eq!(draft["coverage"]["complete"], true);
    assert_eq!(draft["coverage"]["unsupported_operations"], 3);
    let mut expanded = source(json!({
        "/one":{"$ref":"#/components/pathItems/Large"},
        "/two":{"$ref":"#/components/pathItems/Large"},
        "/three":{"$ref":"#/components/pathItems/Large"},
        "/four":{"$ref":"#/components/pathItems/Large"},
        "/five":{"$ref":"#/components/pathItems/Large"}
    }));
    expanded["components"]["pathItems"] =
        json!({"Large":{"get":{"description":"documentation. ".repeat(60000)}}});
    assert!(expanded.to_string().len() < 2 * 1024 * 1024);
    let error = import_openapi(&expanded.to_string()).unwrap_err();
    assert!(error.contains("incomplete") && error.contains("limit"));
    let total = vec![json!({"text":" ".repeat(2 * 1024 * 1024)}); 5];
    assert!(custom_integrations_import(total)
        .unwrap_err()
        .contains("8 MiB"));
}

#[test]
fn swagger_yaml_build_preserves_full_inventory_evidence_and_inactive_draft() {
    let text = r#"swagger: '2.0'
info:
  title: Inventory API
  version: '2026.12'
host: api.example.test
basePath: /v2
schemes: [https]
securityDefinitions:
  login: {type: basic}
security: [{login: []}]
produces: [application/json]
paths:
  /devices:
    get: {operationId: devices, description: 'literal * markdown'}
  /unrelated/admin:
    delete: {operationId: reset}
"#;
    let result = custom_integrations_import(vec![json!({"name":"inventory.yaml","text":text})])
        .expect("structured Swagger YAML must import without model or product calls");
    let draft = &result["definition"];
    assert_eq!(
        draft["coverage"],
        json!({"complete":true,"source_count":1,"known_operations":2,"unsupported_operations":0})
    );
    assert_eq!(draft["servers"], json!(["https://api.example.test/v2"]));
    assert_eq!(draft["auth"], json!({"type":"basic"}));
    let ops = draft["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert!(ops.iter().all(|op| op["read_only"] == false));
    let reset = ops.iter().find(|op| op["id"] == "reset").unwrap();
    assert_eq!(reset["method"], "DELETE");
    assert_eq!(reset["source_evidence"][0]["source"], "inventory.yaml");
    assert_eq!(
        reset["source_evidence"][0]["pointer"],
        "/paths/~1unrelated~1admin/delete"
    );
    assert_eq!(reset["source_evidence"][0]["version"], "2026.12");
    assert_eq!(
        reset["source_evidence"][0]["hash"].as_str().unwrap().len(),
        64
    );
    let rt = runtime();
    let saved = rt.save(None, draft.clone()).unwrap();
    assert!(saved.active.is_none() && !saved.enabled && !saved.tested);
    assert_eq!(rt.list().unwrap()[0].draft, *draft);
    assert!(rt.bind(&saved.id).is_err());
    assert!(rt.activate(&saved.id).is_err());
}
