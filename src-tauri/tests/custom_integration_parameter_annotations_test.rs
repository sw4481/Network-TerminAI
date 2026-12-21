use ccie_terminal_lib::{
    commands::{AppState, VaultState},
    custom_integrations::{builder, Record, Runtime},
    db,
    vault::InMemoryKeyringStore,
};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

fn specification(origin: &str, second_schema: Value) -> Value {
    json!({
        "openapi":"3.0.3", "info":{"title":"Annotated filters","version":"1"},
        "servers":[{"url":origin}], "security":[],
        "paths":{
            "/workflows":{"get":{"operationId":"getWorkflows","parameters":[
                {"in":"query","name":"projectId","schema":{"type":"string"}}
            ]}},
            "/executions":{"get":{"operationId":"getExecutions","parameters":[
                {"in":"query","name":"projectId","schema":second_schema}
            ]}}
        }
    })
}

async fn import(specification: impl ToString) -> (Runtime, Record, tempfile::TempDir) {
    import_named(specification.to_string(), "annotated-filters.json").await
}

async fn import_named(text: String, name: &str) -> (Runtime, Record, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let mut state = AppState::new(db::open_and_migrate(&path).unwrap(), path);
    state.vault = Arc::new(VaultState::new(
        Arc::new(InMemoryKeyringStore::new()),
        Duration::from_secs(60),
    ));
    let result = builder::import_public(&state, None, None, vec![json!({"name":name,"text":text})])
        .await
        .unwrap();
    assert_eq!(result["status"], "completed", "{result}");
    let runtime = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let record = serde_json::from_value(result["record"].clone()).unwrap();
    (runtime, record, directory)
}

fn operation<'a>(definition: &'a Value, id: &str) -> &'a Value {
    definition["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|operation| operation["id"] == id)
        .unwrap()
}

#[tokio::test]
async fn documentation_only_schema_differences_do_not_disable_shared_query_parameters() {
    let (_runtime, record, _directory) = import(specification(
        "https://fixture.invalid",
        json!({"type":"string","example":"example-project"}),
    ))
    .await;
    for id in ["getWorkflows", "getExecutions"] {
        let operation = operation(&record.draft, id);
        assert!(operation["unsupported_reason"].is_null(), "{operation}");
        assert_eq!(operation["read_only"], false, "import is not read approval");
    }
    assert_eq!(record.draft["fields"].as_array().unwrap().len(), 1);
    assert_eq!(record.draft["fields"][0]["source_id"], "query:projectId");
    assert_eq!(
        operation(&record.draft, "getExecutions")["parameters"][0]["schema"]["example"],
        "example-project"
    );
    assert!(record.active.is_none() && !record.enabled);
}

#[tokio::test]
async fn annotated_settings_execute_only_after_read_review_and_cannot_be_overridden() {
    use axum::{http::Uri, Json, Router};
    use parking_lot::Mutex;

    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![rcgen::KeyUsagePurpose::KeyCertSign];
    ca_params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "Integration fixture root CA");
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let server_params = rcgen::CertificateParams::new(vec!["127.0.0.1".into()]).unwrap();
    let server_key = rcgen::KeyPair::generate().unwrap();
    let certificate = server_params.signed_by(&server_key, &ca, &ca_key).unwrap();
    let ca_pem = ca.pem();
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem(
        format!("{}{}", certificate.pem(), ca_pem).into_bytes(),
        server_key.serialize_pem().into_bytes(),
    )
    .await
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed = requests.clone();
    let server = tokio::spawn(async move {
        axum_server::from_tcp_rustls(listener, tls)
            .serve(
                Router::new()
                    .fallback(move |uri: Uri| {
                        let observed = observed.clone();
                        async move {
                            observed.lock().push(uri.to_string());
                            Json(json!({"data":[{"id":"fixture-workflow"}]}))
                        }
                    })
                    .into_make_service(),
            )
            .await
            .unwrap();
    });
    let annotated_schema = json!({
        "type":"string", "title":"Project filter", "description":"A documented project filter",
        "example":"documentation-example", "examples":["another-example"], "deprecated":true
    });
    let (runtime, mut record, _directory) =
        import(specification(&origin, annotated_schema.clone())).await;
    assert_eq!(
        operation(&record.draft, "getExecutions")["parameters"][0]["schema"],
        annotated_schema
    );
    assert!(requests.lock().is_empty());
    for op in record.draft["operations"].as_array_mut().unwrap() {
        assert_eq!(op["read_only"], false);
        if op["id"] == "getWorkflows" {
            op["read_only"] = json!(true);
        }
    }
    record.draft["test_operation"] = json!("getWorkflows");
    let id = record.id.clone();
    runtime.save(Some(id.clone()), record.draft).unwrap();
    runtime.configure(&id, json!({
        "reviewed_reads":["getWorkflows"], "settings":{"query:projectId":"configured-project"},
        "tls":[{"origin":origin,"ca_pem":ca_pem}]
    }), json!({})).unwrap();
    runtime.test_connection(&id).await.unwrap();
    runtime.activate(&id).unwrap();
    let binding = runtime.bind(&id).unwrap();
    let descriptor = runtime.descriptor(&binding).unwrap();
    assert_eq!(operation(&descriptor, "getWorkflows")["executable"], true);
    assert_eq!(operation(&descriptor, "getExecutions")["executable"], false);
    assert_eq!(operation(&descriptor, "getExecutions")["can_change"], true);
    let before = requests.lock().len();
    assert!(runtime
        .read(&binding, "getExecutions", json!({}))
        .await
        .is_err());
    assert_eq!(requests.lock().len(), before);
    runtime
        .read(&binding, "getWorkflows", json!({}))
        .await
        .unwrap();
    let error = runtime
        .read(
            &binding,
            "getWorkflows",
            json!({
                "query":{"projectId":"model-override"}
            }),
        )
        .await
        .unwrap_err();
    assert!(
        error.contains("cannot override a native settings binding"),
        "{error}"
    );
    assert_eq!(requests.lock().len(), before + 1);
    assert!(requests
        .lock()
        .iter()
        .all(|uri| uri == "/workflows?projectId=configured-project"));
    server.abort();
}

#[tokio::test]
async fn real_type_enum_and_default_conflicts_remain_non_executable() {
    for schema in [
        json!({"type":"integer"}),
        json!({"type":"string","enum":["restricted-project"]}),
        json!({"type":"string","default":"different-default"}),
    ] {
        let (_runtime, record, _directory) =
            import(specification("https://fixture.invalid", schema)).await;
        assert!(record.draft["fields"].as_array().unwrap().is_empty());
        for id in ["getWorkflows", "getExecutions"] {
            let operation = operation(&record.draft, id);
            assert!(operation["unsupported_reason"].is_string(), "{operation}");
            assert_eq!(operation["read_only"], false);
        }
        assert!(record.active.is_none() && !record.enabled);
    }
}

#[tokio::test]
#[ignore = "manual replay of the downloaded public n8n specification"]
async fn actual_n8n_spec_retains_project_setting_without_false_conflict_diagnostic() {
    let path =
        std::env::var("CCIE_PARAMETER_SPEC").expect("set CCIE_PARAMETER_SPEC to public spec path");
    let text = std::fs::read_to_string(&path).unwrap();
    let name = std::path::Path::new(&path)
        .file_name()
        .unwrap()
        .to_string_lossy();
    let (_runtime, record, _directory) = import_named(text, &name).await;
    assert_eq!(record.draft["operations"].as_array().unwrap().len(), 223);
    assert!(record.draft["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|field| field["source_id"] == "query:projectId"));
    for id in ["getWorkflows", "getExecutions"] {
        let operation = operation(&record.draft, id);
        let reason = operation["unsupported_reason"].as_str().unwrap_or("");
        assert!(
            !reason.contains("Documented parameters require explicit native settings fields"),
            "{id}: {reason}"
        );
        assert_eq!(operation["read_only"], false);
    }
}
