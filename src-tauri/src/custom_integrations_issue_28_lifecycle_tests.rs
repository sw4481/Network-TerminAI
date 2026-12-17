use super::*;
use crate::{commands::AppState, vault::InMemoryKeyringStore};
use axum::{
    http::{HeaderMap, Method, Uri},
    Json, Router,
};

fn setup() -> (Runtime, Arc<VaultState>, Arc<Mutex<Connection>>, String) {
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
            "Lifecycle",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Lifecycle",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    (
        Runtime::new(db.clone(), vault.clone()).unwrap(),
        vault,
        db,
        envelope.id,
    )
}
async fn service() -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let receipts = Arc::new(Mutex::new(Vec::new()));
    let seen = receipts.clone();
    let router=Router::new().fallback(move|method:Method,uri:Uri,headers:HeaderMap|{let seen=seen.clone();async move{
        seen.lock().push(json!({"method":method.as_str(),"target":uri.to_string(),"authorization":headers.get("authorization").and_then(|v|v.to_str().ok()),"key":headers.get("x-special-auth").and_then(|v|v.to_str().ok()),"tenant":headers.get("x-tenant").and_then(|v|v.to_str().ok())}));
        Json(json!({"ok":true}))
    }});
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (origin, receipts, task)
}
fn basic(origin: &str) -> Value {
    json!({"name":"Legacy Basic lifecycle","servers":[origin],"auth":{"type":"basic"},"fields":[],"test_operation":"health","operations":[
        {"id":"health","method":"GET","path":"/health","read_only":true},
        {"id":"create","method":"POST","path":"/things","read_only":false,"request_body":{"content":{"application/json":{"schema":{"type":"object"}}}}}
    ]})
}

#[tokio::test]
async fn blank_fields_preserve_replace_lock_recovery_and_clear_revoke_every_pending_grant() {
    let (origin, receipts, server) = service().await;
    let (rt, vault, db, envelope) = setup();
    let mut imported=import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Imported Basic compatibility","version":"1"},"servers":[{"url":origin}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],"paths":{"/health":{"get":{"operationId":"health"}},"/things":{"post":{"operationId":"create","requestBody":{"content":{"application/json":{"schema":{"type":"object"}}}}}}}}).to_string()).unwrap();
    for op in imported["operations"].as_array_mut().unwrap() {
        op["read_only"] = json!(op["id"] == "health");
    }
    imported["test_operation"] = json!("health");
    let id = rt.save(None, imported).unwrap().id;
    let config = json!({"vault_envelope_id":envelope,"reviewed_reads":["health"]});
    rt.configure(
        &id,
        config.clone(),
        json!({"username":"native-user","password":"old-secret"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let old = rt.bind(&id).unwrap();
    rt.configure(
        &id,
        config.clone(),
        json!({"username":"","password":"new-secret"}),
    )
    .unwrap();
    // #31: a candidate credential edit does not rotate the installed credential.
    rt.read(&old, "health", json!({})).await.unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert_eq!(
        receipts.lock().last().unwrap()["authorization"],
        format!("Basic {}", STANDARD.encode("native-user:new-secret"))
    );
    // Legacy flat encrypted Basic JSON remains readable without a data migration.
    let metadata = vault.store.list_secrets(&db.lock(), &envelope).unwrap();
    assert_eq!(metadata.len(), 1);
    assert!(metadata[0].metadata.contains_key(VAULT_OWNER_KEY));
    vault
        .store
        .rotate_secret(
            &db.lock(),
            &vault.lock,
            &metadata[0].id,
            Zeroizing::new(br#"{"username":"native-user","password":"new-secret"}"#.to_vec()),
        )
        .unwrap();
    assert!(!rt.list().unwrap()[0].tested);
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let before = receipts.lock().len();
    vault
        .store
        .rotate_secret(
            &db.lock(),
            &vault.lock,
            &metadata[0].id,
            Zeroizing::new(
                br#"{"schemes":{"basic":{"username":"native-user","password":"new-secret"}}}"#
                    .to_vec(),
            ),
        )
        .unwrap();
    assert!(
        rt.test_connection(&id).await.is_err(),
        "new namespaced ciphertext must never acquire a legacy scheme-id alias"
    );
    assert_eq!(receipts.lock().len(), before);
    vault
        .store
        .rotate_secret(
            &db.lock(),
            &vault.lock,
            &metadata[0].id,
            Zeroizing::new(br#"{"username":"native-user","password":"new-secret"}"#.to_vec()),
        )
        .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    vault.lock.lock(&envelope);
    let before = receipts.lock().len();
    assert!(rt.read(&binding, "health", json!({})).await.is_err());
    assert_eq!(receipts.lock().len(), before);
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Lifecycle",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    assert!(rt.read(&binding, "health", json!({})).await.is_err());
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    let before = receipts.lock().len();
    let clearer = rt.clone();
    let clear_id = id.clone();
    assert!(rt
        .request_change(
            &binding,
            "create",
            json!({"body":{"name":"new-secret"}}),
            Duration::from_secs(30),
            move |preview| async move {
                assert!(!serde_json::to_string(&preview)
                    .unwrap()
                    .contains("new-secret"));
                let cleared = clearer.clear_credentials(&clear_id).unwrap();
                assert!(
                    !cleared.configured
                        && !cleared.enabled
                        && !cleared.architect_enabled
                        && !cleared.tested
                );
                Ok(ApprovalDecision::Run(Value::Null))
            }
        )
        .await
        .is_err());
    assert_eq!(receipts.lock().len(), before);
    assert!(rt.bind(&id).is_err());
    assert!(vault
        .store
        .list_secrets(&db.lock(), &envelope)
        .unwrap()
        .is_empty());
    assert!(rt
        .configure(&id, config.clone(), json!({"username":"","password":""}))
        .is_err());
    rt.configure(
        &id,
        config,
        json!({"username":"restored-user","password":"restored-password"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn changing_destination_or_auth_realm_cannot_reuse_blank_old_credentials() {
    let (a, seen_a, server_a) = service().await;
    let (b, seen_b, server_b) = service().await;
    let (rt, _vault, _db, envelope) = setup();
    let id = rt.save(None, basic(&a)).unwrap().id;
    let config = json!({"vault_envelope_id":envelope,"reviewed_reads":["health"]});
    rt.configure(
        &id,
        config.clone(),
        json!({"username":"native-user","password":"native-password"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let edited = rt.save(Some(id.clone()), basic(&b)).unwrap();
    assert_eq!(edited.authentication["requires_reentry"], true);
    assert!(
        rt.test_connection(&id).await.is_err(),
        "a draft test must not bypass credential re-entry and send old credentials to a new origin"
    );
    assert!(seen_b.lock().is_empty());
    assert!(rt
        .configure(&id, config.clone(), json!({"username":"","password":""}))
        .is_err());
    assert!(seen_b.lock().is_empty());
    assert_eq!(seen_a.lock().len(), 1);
    rt.configure(
        &id,
        config,
        json!({"username":"new-user","password":"new-password"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    assert_eq!(seen_b.lock().len(), 1);
    server_a.abort();
    server_b.abort();
}

#[tokio::test]
async fn flat_basic_is_never_broadcast_across_distinct_named_realms_and_origins() {
    let (a, seen_a, server_a) = service().await;
    let (b, seen_b, server_b) = service().await;
    let (rt, _vault, _db, envelope) = setup();
    let mut draft=import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Distinct Basic realms","version":"1"},"servers":[{"url":a}],"components":{"securitySchemes":{"left":{"type":"http","scheme":"basic"},"right":{"type":"http","scheme":"basic"}}},"security":[{"left":[]}],"paths":{"/health":{"get":{"operationId":"health"}},"/other":{"get":{"operationId":"other","servers":[{"url":b}],"security":[{"right":[]}]}}}}).to_string()).unwrap();
    for op in draft["operations"].as_array_mut().unwrap() {
        op["read_only"] = json!(true);
    }
    draft["test_operation"] = json!("health");
    let id = rt.save(None, draft).unwrap().id;
    let config = json!({"vault_envelope_id":envelope,"reviewed_reads":["health","other"]});
    assert!(rt
        .configure(
            &id,
            config.clone(),
            json!({"username":"must-not-broadcast","password":"must-not-broadcast"})
        )
        .is_err());
    assert!(seen_a.lock().is_empty() && seen_b.lock().is_empty());
    rt.configure(&id,config,json!({"schemes":{"left":{"username":"left-user","password":"left-password"},"right":{"username":"right-user","password":"right-password"}}})).unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    rt.read(&binding, "other", json!({})).await.unwrap();
    use base64::{engine::general_purpose::STANDARD, Engine};
    assert_eq!(
        seen_a.lock()[0]["authorization"],
        format!("Basic {}", STANDARD.encode("left-user:left-password"))
    );
    assert_eq!(
        seen_b.lock()[0]["authorization"],
        format!("Basic {}", STANDARD.encode("right-user:right-password"))
    );
    server_a.abort();
    server_b.abort();
}

#[tokio::test]
async fn operation_or_choices_and_anonymous_overrides_never_fall_back_or_combine_auth() {
    let (origin, received, server) = service().await;
    let (rt, _vault, _db, envelope) = setup();
    let mut draft=import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Security choices","version":"1"},"servers":[{"url":origin}],
        "components":{"securitySchemes":{"key":{"type":"apiKey","in":"header","name":"X-Special-Auth"},"bearer":{"type":"http","scheme":"bearer"},"mtls":{"type":"mutualTLS"}}},"security":[{"key":[]}],
        "paths":{"/health":{"get":{"operationId":"health","security":[{"key":[]},{"bearer":[]}]}},"/public":{"get":{"operationId":"public","security":[]}},
            "/create":{"post":{"operationId":"create"}},"/combined":{"post":{"operationId":"combined","security":[{"key":[],"bearer":[]}]}},"/mtls":{"get":{"operationId":"mtls","security":[{"mtls":[]}]}}}}).to_string()).unwrap();
    for op in draft["operations"].as_array_mut().unwrap() {
        if ["health", "public"].contains(&op["id"].as_str().unwrap()) {
            op["read_only"] = json!(true);
        }
    }
    draft["test_operation"] = json!("health");
    let record = rt.save(None, draft).unwrap();
    let id = record.id;
    let mut config = json!({"vault_envelope_id":envelope,"reviewed_reads":["health","public"]});
    let creds = json!({"schemes":{"key":{"api_key":"native-owned-key"},"bearer":{"token":"native-owned-bearer"}}});
    assert!(rt.configure(&id, config.clone(), creds.clone()).is_err());
    assert!(received.lock().is_empty());
    config["auth"] = json!({"selections":{"health":1}});
    rt.configure(&id, config, creds).unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    rt.read(&binding, "public", json!({})).await.unwrap();
    assert!(received.lock().last().unwrap()["authorization"].is_null());
    assert!(received.lock().last().unwrap()["key"].is_null());
    rt.request_change(
        &binding,
        "create",
        json!({}),
        Duration::from_secs(30),
        |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
    )
    .await
    .unwrap();
    assert_eq!(received.lock().last().unwrap()["key"], "native-owned-key");
    assert!(received.lock().last().unwrap()["authorization"].is_null());
    let inventory = rt.descriptor(&binding).unwrap();
    assert_eq!(inventory["operations"].as_array().unwrap().len(), 5);
    let before = received.lock().len();
    for op in ["combined", "mtls"] {
        assert!(rt
            .request_change(
                &binding,
                op,
                json!({}),
                Duration::from_secs(30),
                |_| async { panic!("unsupported security cannot ask for approval") }
            )
            .await
            .is_err());
    }
    assert_eq!(received.lock().len(), before);
    server.abort();
}

#[tokio::test]
async fn a_documented_anonymous_integration_needs_no_vault_and_sends_no_auth() {
    let (origin, received, server) = service().await;
    let (rt, vault, _db, envelope) = setup();
    vault.lock.lock(&envelope);
    let mut draft=import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Public API","version":"1"},"servers":[{"url":origin}],"security":[],"paths":{"/health":{"get":{"operationId":"health"}}}}).to_string()).unwrap();
    draft["operations"][0]["read_only"] = json!(true);
    draft["test_operation"] = json!("health");
    let id = rt.save(None, draft).unwrap().id;
    rt.configure(&id, json!({"reviewed_reads":["health"]}), json!({}))
        .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    rt.read(&binding, "health", json!({})).await.unwrap();
    assert_eq!(received.lock().len(), 2);
    assert!(received.lock().iter().all(|r| r["authorization"].is_null()));
    server.abort();
}

#[tokio::test]
async fn missing_security_defaults_are_anonymous_but_null_unknown_and_or_fallback_are_not() {
    let (origin, received, server) = service().await;
    let (rt, _vault, _db, _envelope) = setup();
    let base = json!({"openapi":"3.0.3","info":{"title":"Anonymous semantics","version":"1"},"servers":[{"url":origin}],"paths":{"/health":{"get":{"operationId":"health"}}}});
    let prepare = |document: &Value| {
        let mut draft = import_openapi(&document.to_string()).unwrap();
        draft["operations"][0]["read_only"] = json!(true);
        draft["test_operation"] = json!("health");
        draft
    };
    let id = rt.save(None, prepare(&base)).unwrap().id;
    rt.configure(&id, json!({"reviewed_reads":["health"]}), json!({}))
        .unwrap();
    rt.test_connection(&id).await.unwrap();
    let before = received.lock().len();
    for malformed in [
        Value::Null,
        json!("unknown"),
        json!({"unknown":[]}),
        json!([{"unknown":[]}]),
    ] {
        let mut document = base.clone();
        document["security"] = malformed;
        let id = rt.save(None, prepare(&document)).unwrap().id;
        assert!(rt
            .configure(&id, json!({"reviewed_reads":["health"]}), json!({}))
            .is_err());
    }
    let mut alternatives = base.clone();
    alternatives["security"] = json!([{"unknown":[]},{}]);
    let record = rt.save(None, prepare(&alternatives)).unwrap();
    assert!(record.authentication["operations"][0]["selection"].is_null());
    assert!(rt
        .configure(&record.id, json!({"reviewed_reads":["health"]}), json!({}))
        .is_err());
    assert_eq!(received.lock().len(), before);
    assert!(rt.configure(
        &record.id,
        json!({"reviewed_reads":["health"],"auth":{"selections":{"health":1}}}),
        json!({}),
    ).is_err(),"an unclassifiable authentication contract cannot become anonymous through another alternative");
    assert_eq!(received.lock().len(), before);
    let mut no_origin = base;
    no_origin.as_object_mut().unwrap().remove("servers");
    let record = rt.save(None, prepare(&no_origin)).unwrap();
    assert!(record.draft["operations"][0]["unsupported_reason"].is_string());
    assert!(rt
        .configure(&record.id, json!({"reviewed_reads":["health"]}), json!({}))
        .is_err());
    server.abort();
}

async fn tls_service() -> (
    String,
    String,
    tempfile::TempDir,
    tokio::task::JoinHandle<()>,
) {
    tls_service_with(vec!["localhost".into(), "127.0.0.1".into()], false).await
}
async fn tls_service_with(
    names: Vec<String>,
    client_only: bool,
) -> (
    String,
    String,
    tempfile::TempDir,
    tokio::task::JoinHandle<()>,
) {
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
    let mut server_params = rcgen::CertificateParams::new(names).unwrap();
    if client_only {
        server_params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ClientAuth];
    }
    let server_key = rcgen::KeyPair::generate().unwrap();
    let certificate = server_params.signed_by(&server_key, &ca, &ca_key).unwrap();
    let pem = ca.pem();
    let directory = tempfile::tempdir().unwrap();
    let cert = directory.path().join("server.pem");
    let key = directory.path().join("server-key.pem");
    std::fs::write(&cert, format!("{}{}", certificate.pem(), ca.pem())).unwrap();
    std::fs::write(&key, server_key.serialize_pem()).unwrap();
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key)
        .await
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum_server::from_tcp_rustls(listener, tls)
            .serve(
                Router::new()
                    .fallback(|| async { Json(json!({"ok":true})) })
                    .into_make_service(),
            )
            .await
            .unwrap();
    });
    (origin, pem, directory, task)
}
#[tokio::test]
async fn explicit_public_ca_snapshot_enables_only_its_reviewed_origin_and_invalidates_leases() {
    let (origin, pem, _directory, server) = tls_service().await;
    let (rt, _vault, _db, envelope) = setup();
    let id = rt.save(None, basic(&origin)).unwrap().id;
    let config = json!({"vault_envelope_id":envelope,"reviewed_reads":["health"]});
    rt.configure(
        &id,
        config.clone(),
        json!({"username":"native-user","password":"native-owned-password"}),
    )
    .unwrap();
    assert!(rt.test_connection(&id).await.is_err());
    let mut trusted = config.clone();
    trusted["tls"] = json!([{"origin":origin,"ca_pem":pem}]);
    rt.configure(&id, trusted, json!({"username":"","password":""}))
        .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    assert_eq!(
        rt.read(&binding, "health", json!({})).await.unwrap(),
        json!({"ok":true})
    );
    let mut clear = config.clone();
    clear["tls"] = json!([{"origin":origin,"clear":true}]);
    rt.configure(&id, clear, json!({})).unwrap();
    // #31: clearing candidate CA trust cannot strip installed CA trust.
    assert!(rt.descriptor(&binding).is_ok());
    rt.read(&binding, "health", json!({})).await.unwrap();
    assert!(rt.test_connection(&id).await.is_err());
    for (scope, certificate) in [
        (
            "https://not-reviewed.invalid",
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----",
        ),
        (
            origin.as_str(),
            "-----BEGIN PRIVATE KEY-----\nforbidden\n-----END PRIVATE KEY-----",
        ),
    ] {
        let mut invalid = config.clone();
        invalid["tls"] = json!([{"origin":scope,"ca_pem":certificate}]);
        assert!(rt.configure(&id, invalid, json!({})).is_err());
    }
    server.abort();
}

#[tokio::test]
async fn trusted_root_does_not_disable_hostname_or_server_certificate_usage_verification() {
    for (names, client_only) in [
        (vec!["wrong-host.invalid".into()], false),
        (vec!["127.0.0.1".into()], true),
    ] {
        let (origin, pem, _directory, server) = tls_service_with(names, client_only).await;
        let (rt, _vault, _db, envelope) = setup();
        let id = rt.save(None, basic(&origin)).unwrap().id;
        rt.configure(&id,json!({"vault_envelope_id":envelope,"reviewed_reads":["health"],"tls":[{"origin":origin,"ca_pem":pem}]}),json!({"username":"native-user","password":"native-owned-password"})).unwrap();
        let error = rt.test_connection(&id).await.unwrap_err();
        assert!(error.contains("TLS") && !error.contains("native-owned-password"));
        assert!(!rt.list().unwrap()[0].tested);
        server.abort();
    }
}

#[tokio::test]
async fn api_server_trust_is_not_inherited_by_a_separate_token_origin_with_the_same_ca() {
    let (origin, pem, directory, server) = tls_service().await;
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(
        directory.path().join("server.pem"),
        directory.path().join("server-key.pem"),
    )
    .await
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let token_origin = format!("https://{}", listener.local_addr().unwrap());
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = count.clone();
    let token_server = tokio::spawn(async move {
        axum_server::from_tcp_rustls(listener, tls)
            .serve(
                Router::new()
                    .fallback(move || {
                        let observed = observed.clone();
                        async move {
                            observed.fetch_add(1, Ordering::SeqCst);
                            Json(json!({"ok":true}))
                        }
                    })
                    .into_make_service(),
            )
            .await
            .unwrap();
    });
    let (rt, _vault, _db, envelope) = setup();
    let token_url = format!("{token_origin}/token");
    let mut draft=import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Separate TLS origins","version":"1"},"servers":[{"url":origin}],"components":{"securitySchemes":{"oauth":{"type":"oauth2","flows":{"clientCredentials":{"tokenUrl":token_url,"scopes":{}}}}}},"security":[{"oauth":[]}],"paths":{"/health":{"get":{"operationId":"health"}}}}).to_string()).unwrap();
    draft["operations"][0]["read_only"] = json!(true);
    draft["test_operation"] = json!("health");
    let id = rt.save(None, draft).unwrap().id;
    let mut values = json!({"vault_envelope_id":envelope,"reviewed_reads":["health"],"auth":{"oauth":{"oauth":{"token_url":token_url,"client_auth":"basic","scopes":[],"reviewed":true}}},"tls":[{"origin":origin,"ca_pem":pem}]});
    rt.configure(
        &id,
        values.clone(),
        json!({"schemes":{"oauth":{"client_id":"native-client","client_secret":"native-secret"}}}),
    )
    .unwrap();
    let error = rt.test_connection(&id).await.unwrap_err();
    assert!(error.contains("token connection failed"));
    assert_eq!(count.load(Ordering::SeqCst), 0);
    values["tls"] = json!([{"origin":token_origin,"ca_pem":pem}]);
    rt.configure(&id, values, json!({})).unwrap();
    let error = rt.test_connection(&id).await.unwrap_err();
    assert!(error.contains("Invalid OAuth token response"));
    assert_eq!(count.load(Ordering::SeqCst), 1);
    token_server.abort();
    server.abort();
}

fn owned_auth_document(origin: &str) -> Value {
    json!({"openapi":"3.0.3","info":{"title":"Owned auth fields","version":"1"},"servers":[{"url":origin}],
    "components":{"securitySchemes":{"headerKey":{"type":"apiKey","in":"header","name":"X-Special-Auth"},"queryKey":{"type":"apiKey","in":"query","name":"tenant"}}},"security":[{"headerKey":[]},{"queryKey":[]}],
    "paths":{"/health":{"get":{"operationId":"health","parameters":[
        {"in":"header","name":"x-special-auth","schema":{"type":"string","default":"doc-owned-auth-default"}},
        {"in":"query","name":"tenant","schema":{"type":"string","default":"doc-owned-auth-default"}},
        {"in":"header","name":"X-Tenant","required":true,"schema":{"type":"string","default":"business-blue"}}
    ]}}}})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python sidecar; run with --include-ignored"]
async fn public_builder_keeps_every_effective_auth_default_out_of_actual_model_and_settings() {
    let (origin, received, server) = service().await;
    let directory = tempfile::tempdir().unwrap();
    let db_path = directory.path().join("sessions.db");
    let mut state = AppState::new(crate::db::open_and_migrate(&db_path).unwrap(), db_path);
    state.vault = Arc::new(VaultState::new(
        Arc::new(InMemoryKeyringStore::new()),
        Duration::from_secs(600),
    ));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let observation = directory.path().join("auth-metadata.jsonl");
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        root.join("sidecar/.venv/bin/python")
            .to_string_lossy()
            .into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_28_sidecar.py")
                .to_string_lossy()
                .into_owned(),
            "--observation".into(),
            observation.to_string_lossy().into_owned(),
        ],
    ));
    let built = builder::build(
        &state,
        None,
        None,
        "Create all documented native operations".into(),
        vec![json!({"name":"auth.json","text":owned_auth_document(&origin).to_string()})],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(built["status"], "completed");
    assert_eq!(built["questions"], json!([]));
    let fields = built["definition"]["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0]["source_id"], "header:X-Tenant");
    let model = std::fs::read_to_string(&observation).unwrap();
    assert!(!model.contains("doc-owned-auth-default"));
    assert!(model.contains("business-blue"));
    for (schemes, security, unsupported) in [
        (
            json!({"oauth":{"type":"oauth2","flows":{"clientCredentials":{"tokenUrl":format!("{origin}/token"),"scopes":{}}}}}),
            json!([{"oauth":[]}]),
            false,
        ),
        (
            json!({"a":{"type":"http","scheme":"basic"},"b":{"type":"http","scheme":"bearer"}}),
            json!([{"a":[],"b":[]}]),
            true,
        ),
        (
            json!({"mtls":{"type":"mutualTLS"}}),
            json!([{"mtls":[]}]),
            true,
        ),
    ] {
        let source = json!({"openapi":"3.0.3","info":{"title":"Auth capability clarification","version":"1"},"servers":[{"url":origin}],"components":{"securitySchemes":schemes},"security":security,"paths":{"/health":{"get":{"operationId":"health"}}}});
        let result = builder::build(
            &state,
            None,
            None,
            "Retain every documented operation".into(),
            vec![json!({"name":"capability.json","text":source.to_string()})],
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(result["status"], "completed");
        assert_eq!(
            result["questions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|q| q.as_str().unwrap_or("").contains("authentication scheme")),
            unsupported
        );
        assert_eq!(
            result["definition"]["operations"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            result["definition"]["operations"][0]["unsupported_reason"].is_string(),
            unsupported
        );
    }
    let envelope = state
        .vault
        .store
        .create_envelope(
            &state.db.lock(),
            "Builder auth",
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
            "Builder auth",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let id = built["record"]["id"].as_str().unwrap().to_owned();
    let mut draft = built["definition"].clone();
    draft["operations"][0]["read_only"] = json!(true);
    rt.save(Some(id.clone()), draft).unwrap();
    let mut config = json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"],"settings":{"header:X-Tenant":"business-blue"},"auth":{"selections":{"health":0}}});
    config["settings"]["query:tenant"] = json!("must-not-be-plaintext");
    assert!(rt
        .configure(
            &id,
            config.clone(),
            json!({"schemes":{"headerKey":{"api_key":"native-owned-key"}}})
        )
        .is_err());
    config["settings"]
        .as_object_mut()
        .unwrap()
        .remove("query:tenant");
    let record = rt
        .configure(
            &id,
            config,
            json!({"schemes":{"headerKey":{"api_key":"native-owned-key"}}}),
        )
        .unwrap();
    assert!(!record.values.to_string().contains("doc-owned-auth-default"));
    rt.test_connection(&id).await.unwrap();
    assert_eq!(received.lock().last().unwrap()["key"], "native-owned-key");
    assert_eq!(received.lock().last().unwrap()["tenant"], "business-blue");
    assert!(!received.lock().last().unwrap()["target"]
        .as_str()
        .unwrap()
        .contains("tenant="));
    server.abort();
}
