//! Explicit instance binding is exercised through public import/runtime and HTTP.
use super::*;
use crate::vault::InMemoryKeyringStore;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn runtime() -> Runtime {
    Runtime::new(
        Arc::new(Mutex::new(
            crate::db::open_and_migrate(std::path::Path::new(":memory:")).unwrap(),
        )),
        Arc::new(VaultState::new(
            Arc::new(InMemoryKeyringStore::new()),
            Duration::from_secs(600),
        )),
    )
    .unwrap()
}

#[tokio::test]
async fn explicit_instance_binding_connects_relative_contract_only_after_reviewed_test_and_activation(
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_base = format!("http://{}/api/v1", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let received = requests.clone();
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut bytes = Vec::new();
            let mut buffer = [0; 2048];
            loop {
                let count = socket.read(&mut buffer).await.unwrap();
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
                if bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                    break;
                }
            }
            received.lock().push(String::from_utf8(bytes).unwrap());
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
        }
    });
    let declared = json!([{"url":"/api/v1"}]);
    let mut definition = import_openapi(&json!({
        "openapi":"3.0.3", "info":{"title":"Operator-selected instance", "version":"1"},
        "servers":declared, "security":[],
        "paths":{"/health":{"get":{"operationId":"health"}}, "/unrelated":{"delete":{"operationId":"unrelated"}}}
    }).to_string()).unwrap();
    let original_servers = definition["servers"].clone();
    let original_contract = definition["operations"].clone();
    definition["endpoint_binding_required"] = json!(true);
    definition["endpoint_binding"] = json!({
        "server_scope":"03f5871a66902b7279d12351ab2866819e981a349a40a5ac800b74c31ac493cd",
        "api_base_url":api_base, "insecure_http_acknowledged":true
    });
    let health = definition["operations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|op| op["id"] == "health")
        .unwrap();
    health["read_only"] = json!(true);
    definition["test_operation"] = json!("health");
    let runtime = runtime();
    let draft = runtime.save(None, definition).unwrap();
    let configured = runtime.configure(&draft.id, json!({"reviewed_reads":["health"]}), json!({}))
        .expect("a separately confirmed instance endpoint must resolve the documented relative server without changing its contract");
    assert!(configured.configured && !configured.enabled && !configured.tested);
    assert!(
        requests.lock().is_empty(),
        "saving/binding/configuring must not contact the instance"
    );
    assert_eq!(configured.draft["servers"], original_servers);
    for before in original_contract.as_array().unwrap() {
        let after = configured.draft["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == before["id"])
            .unwrap();
        assert_eq!(after["documented_contract"], before["documented_contract"]);
        assert_eq!(after["effective_servers"], before["effective_servers"]);
    }
    let tested = runtime.test_candidate(&draft.id).await.unwrap();
    assert_eq!(tested["ok"], true);
    runtime
        .activate_checked(
            &draft.id,
            tested["revision"].as_u64().unwrap(),
            tested["test_receipt"].as_str().unwrap(),
        )
        .unwrap();
    let binding = runtime.bind(&draft.id).unwrap();
    assert_eq!(
        runtime.read(&binding, "health", json!({})).await.unwrap()["ok"],
        true
    );
    {
        let observed = requests.lock();
        assert_eq!(observed.len(), 2);
        assert!(observed
            .iter()
            .all(|request| request.starts_with("GET /api/v1/health HTTP/1.1\r\n")));
        assert!(observed
            .iter()
            .all(|request| !request.to_ascii_lowercase().contains("authorization:")));
    }
    server.abort();
}

fn bound_catalog(api_base: &str) -> Value {
    let mut definition = import_openapi(
        &json!({
            "openapi":"3.0.3", "info":{"title":"Binding validation", "version":"1"},
            "servers":[{"url":"/api/v1"}], "security":[],
            "paths":{"/health":{"get":{"operationId":"health"}}}
        })
        .to_string(),
    )
    .unwrap();
    definition["endpoint_binding_required"] = json!(true);
    definition["endpoint_binding"] = json!({
        "server_scope":"03f5871a66902b7279d12351ab2866819e981a349a40a5ac800b74c31ac493cd",
        "api_base_url":api_base, "insecure_http_acknowledged":false
    });
    definition
}

#[test]
fn endpoint_binding_rejects_stale_scopes_plaintext_without_ack_and_credential_bearing_urls() {
    let rt = runtime();
    let https = bound_catalog("https://instance.example.test/api/v1");
    let record = rt.save(None, https.clone()).unwrap();
    assert_eq!(
        record.authentication["api_origins"],
        json!(["https://instance.example.test"])
    );
    assert_eq!(
        record.authentication["endpoint_options"][0]["operation_count"],
        1
    );
    assert_eq!(
        record.authentication["endpoint_options"][0]["documented_servers"],
        json!([{"url":"/api/v1"}])
    );
    assert!(!record.enabled && !record.configured && !record.tested);
    let mut cases = Vec::new();
    let mut stale = https.clone();
    stale["endpoint_binding"]["server_scope"] = json!("0".repeat(64));
    cases.push(stale);
    let mut changed = https.clone();
    changed["operations"][0]["effective_servers"][0]["url"] = json!("/api/v2");
    cases.push(changed);
    for url in [
        "http://127.0.0.1:1/api/v1",
        "https://user:password@instance.example.test/api/v1",
        "https://instance.example.test/api/v1?key=not-a-secret",
        "https://instance.example.test/api/v1#fragment",
        "ftp://instance.example.test/api/v1",
    ] {
        let mut invalid = https.clone();
        invalid["endpoint_binding"]["api_base_url"] = json!(url);
        cases.push(invalid);
    }
    let mut unexpected = https;
    unexpected["endpoint_binding"]["credentials"] = json!("not allowed here");
    cases.push(unexpected);
    for invalid in cases {
        assert!(rt.save(None, invalid).is_err(), "unreviewed, stale or credential-bearing endpoint must fail before configuration/network I/O");
    }
}

#[test]
fn malformed_endpoint_policy_cannot_be_treated_as_a_legacy_unbound_catalog() {
    let rt = runtime();
    let mut definition = import_openapi(
        &json!({
            "openapi":"3.0.3", "info":{"title":"Endpoint policy type", "version":"1"},
            "servers":[{"url":"https://documented.example.test/api/v1"}], "security":[],
            "paths":{"/health":{"get":{"operationId":"health"}}}
        })
        .to_string(),
    )
    .unwrap();
    definition["endpoint_binding_required"] = json!("true");
    assert!(
        rt.save(None, definition).is_err(),
        "a malformed required-binding flag cannot silently select the documented destination"
    );
}

#[test]
fn endpoint_binding_does_not_redirect_other_operation_server_groups_or_weaken_oauth_and_ca_https() {
    let mut definition = import_openapi(&json!({
        "openapi":"3.0.3", "info":{"title":"Separate scopes", "version":"1"},
        "servers":[{"url":"/api/v1"}], "security":[],
        "paths":{"/health":{"get":{"operationId":"health"}}, "/outside":{"get":{"operationId":"outside","servers":[{"url":"https://other.example.test/v2"}]}}}
    }).to_string()).unwrap();
    definition["endpoint_binding_required"] = json!(true);
    definition["endpoint_binding"] =
        bound_catalog("http://127.0.0.1:1/api/v1")["endpoint_binding"].clone();
    definition["endpoint_binding"]["insecure_http_acknowledged"] = json!(true);
    let rt = runtime();
    let record = rt.save(None, definition).unwrap();
    assert_eq!(
        record.authentication["api_origins"],
        json!(["http://127.0.0.1:1"])
    );
    assert_eq!(record.authentication["ca_origins"], json!([]));
    assert_eq!(
        record.authentication["endpoint_options"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let outside = record.draft["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == "outside")
        .unwrap();
    assert_eq!(
        outside["effective_servers"],
        json!([{"url":"https://other.example.test/v2"}])
    );
    assert!(outside["unsupported_reason"]
        .as_str()
        .unwrap()
        .contains("scope"));
    let mut oauth = bound_catalog("http://127.0.0.1:1/api/v1");
    oauth["endpoint_binding"]["insecure_http_acknowledged"] = json!(true);
    oauth["operations"][0]["effective_security"] = json!([{"oauth":[]}]);
    oauth["operations"][0]["security_schemes"] = json!({"oauth":{"type":"oauth2","flows":{"clientCredentials":{"tokenUrl":"http://192.0.2.10/token","scopes":{}}}}});
    let record = rt.save(None, oauth).unwrap();
    let scheme = record.authentication["schemes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|scheme| scheme["id"] == "oauth")
        .unwrap();
    assert_eq!(scheme["supported"], false);
    assert!(scheme["reason"].as_str().unwrap().contains("HTTPS"));
}

async fn credential_endpoint(
    label: &'static str,
) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api/v1", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let received = requests.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut bytes = Vec::new();
            let mut buffer = [0; 2048];
            loop {
                let count = stream.read(&mut buffer).await.unwrap();
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..count]);
                if bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                    break;
                }
            }
            received.lock().push(String::from_utf8(bytes).unwrap());
            let body = json!({"target":label}).to_string();
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (url, requests, task)
}

#[tokio::test]
async fn changing_only_an_instance_binding_preserves_active_credentials_and_rejects_cross_recipient_reuse(
) {
    let (a, a_requests, a_server) = credential_endpoint("a").await;
    let (b, b_requests, b_server) = credential_endpoint("b").await;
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
            "Endpoint realm fixture",
            None,
            Zeroizing::new(b"synthetic endpoint passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Endpoint realm fixture",
            Zeroizing::new(b"synthetic endpoint passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(db, vault).unwrap();
    let mut definition = import_openapi(&json!({
        "openapi":"3.0.3", "info":{"title":"Per-instance principal", "version":"1"},
        "servers":[{"url":"/api/v1"}],
        "components":{"securitySchemes":{"key":{"type":"apiKey","in":"header","name":"X-Bound-Key"}}},
        "security":[{"key":[]}], "paths":{"/health":{"get":{"operationId":"health"}}}
    }).to_string()).unwrap();
    definition["endpoint_binding_required"] = json!(true);
    definition["endpoint_binding"] = bound_catalog(&a)["endpoint_binding"].clone();
    definition["endpoint_binding"]["insecure_http_acknowledged"] = json!(true);
    definition["operations"][0]["read_only"] = json!(true);
    definition["test_operation"] = json!("health");
    let saved = rt.save(None, definition.clone()).unwrap();
    let values = json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"]});
    rt.configure(
        &saved.id,
        values.clone(),
        json!({"schemes":{"key":{"api_key":"key-a"}}}),
    )
    .unwrap();
    assert!(a_requests.lock().is_empty() && b_requests.lock().is_empty());
    let tested = rt.test_candidate(&saved.id).await.unwrap();
    rt.activate_checked(
        &saved.id,
        tested["revision"].as_u64().unwrap(),
        tested["test_receipt"].as_str().unwrap(),
    )
    .unwrap();
    let active_a = rt.bind(&saved.id).unwrap();
    assert_eq!(
        rt.read(&active_a, "health", json!({})).await.unwrap()["target"],
        "a"
    );
    assert!(rt
        .protected_origins()
        .unwrap()
        .contains(a.trim_end_matches("/api/v1")));
    definition["endpoint_binding"]["api_base_url"] = json!(b);
    let pending = rt.save(Some(saved.id.clone()), definition).unwrap();
    assert!(pending.enabled && pending.has_pending_replacement);
    assert_eq!(pending.authentication["requires_reentry"], true);
    assert_eq!(pending.replacement_review["destinations"]["changed"], true);
    assert!(rt.configure(&saved.id, values.clone(), json!({})).is_err(), "an unchanged documented server group cannot broadcast active credentials to a newly bound recipient");
    assert_eq!(
        rt.read(&active_a, "health", json!({})).await.unwrap()["target"],
        "a"
    );
    rt.configure(
        &saved.id,
        values,
        json!({"schemes":{"key":{"api_key":"key-b"}}}),
    )
    .unwrap();
    assert_eq!(
        rt.read(&active_a, "health", json!({})).await.unwrap()["target"],
        "a"
    );
    assert!(
        b_requests.lock().is_empty(),
        "candidate binding and fresh credentials do not test or activate themselves"
    );
    let tested = rt.test_candidate(&saved.id).await.unwrap();
    rt.activate_checked(
        &saved.id,
        tested["revision"].as_u64().unwrap(),
        tested["test_receipt"].as_str().unwrap(),
    )
    .unwrap();
    let before = a_requests.lock().len();
    assert!(rt.read(&active_a, "health", json!({})).await.is_err());
    assert_eq!(a_requests.lock().len(), before);
    assert_eq!(
        rt.read(&rt.bind(&saved.id).unwrap(), "health", json!({}))
            .await
            .unwrap()["target"],
        "b"
    );
    assert!(a_requests.lock().iter().all(|request| request
        .to_ascii_lowercase()
        .contains("x-bound-key: key-a")
        && !request.contains("key-b")));
    assert!(b_requests.lock().iter().all(|request| request
        .to_ascii_lowercase()
        .contains("x-bound-key: key-b")
        && !request.contains("key-a")));
    let protected = rt.protected_origins().unwrap();
    assert!(
        protected.contains(b.trim_end_matches("/api/v1"))
            && !protected.contains(a.trim_end_matches("/api/v1"))
    );
    a_server.abort();
    b_server.abort();
}
