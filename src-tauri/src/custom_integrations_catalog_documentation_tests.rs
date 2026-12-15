//! Documentary requirements reach the model descriptor without becoming execution grants.
use super::*;
use crate::vault::InMemoryKeyringStore;
use axum::{http::Uri, Json, Router};

async fn assert_catalog_documentation(review_roles: bool) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(move |uri: Uri| {
                let observed = observed.clone();
                async move {
                    observed.lock().push(uri.to_string());
                    Json(json!({"ok":true}))
                }
            }),
        )
        .await
        .unwrap();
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
            "Documentation fixture",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Documentation fixture",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let security = json!([{"key":[]}]);
    let description = "Requires inventory:inspect permission to inspect the lunar archive.";
    let extension = json!({"edition":"lunar","limits":[3,false,null]});
    let source = json!({
        "openapi":"3.0.3","info":{"title":"Documentary requirements","version":"1"},
        "servers":[{"url":base}],
        "components":{"securitySchemes":{"key":{"type":"apiKey","in":"header","name":"X-Fixture-Key"}}},
        "security":security,
        "paths":{
            "/health":{"get":{"operationId":"health"}},
            "/roles":{"get":{
                "operationId":"roles","summary":"List entries","description":description,
                "x-required-scope":"inventory:inspect","x-unrelated-vendor":extension,
                "responses":{
                    "200":{"description":"Entries returned"},
                    "403":{"description":"Deployment capability is unavailable"},
                    "default":{"description":"Other documented failure"}
                }
            }}
        }
    });
    let mut definition = crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":"documentary-requirements.json","text":source.to_string()}),
    ])
    .unwrap()["definition"]
        .clone();
    let mut reviewed = vec![json!("health")];
    if review_roles {
        reviewed.push(json!("roles"));
    }
    for operation in definition["operations"].as_array_mut().unwrap() {
        assert_eq!(
            operation["read_only"], false,
            "GET is not an automatic grant"
        );
        if operation["id"] == "health" || review_roles && operation["id"] == "roles" {
            operation["read_only"] = json!(true);
        }
    }
    definition["test_operation"] = json!("health");
    let runtime = Runtime::new(db, vault).unwrap();
    let record = runtime.save(None, definition).unwrap();
    runtime
        .configure(
            &record.id,
            json!({"vault_envelope_id":envelope.id,"reviewed_reads":reviewed}),
            json!({"schemes":{"key":{"api_key":"synthetic-documentation-key"}}}),
        )
        .unwrap();
    assert!(
        requests.lock().is_empty(),
        "import/save/configure cannot call the product"
    );
    runtime.test_connection(&record.id).await.unwrap();
    runtime.activate(&record.id).unwrap();
    let binding = runtime.bind(&record.id).unwrap();
    let descriptor = runtime.descriptor(&binding).unwrap();
    let operation = descriptor["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|operation| operation["id"] == "roles")
        .unwrap();
    assert_eq!(operation["read_only"], review_roles);
    assert_eq!(operation["executable"], review_roles);
    assert_eq!(operation["can_change"], !review_roles);
    if !review_roles {
        let error = runtime
            .read(&binding, "roles", json!({}))
            .await
            .unwrap_err();
        assert!(error.contains("approval"), "{error}");
    }
    assert_eq!(
        *requests.lock(),
        vec!["/health"],
        "descriptor inspection and rejected reads must not call the product"
    );
    assert_eq!(operation["documentation"]["description"], description);
    assert_eq!(
        operation["documentation"]["security_requirements"],
        security
    );
    assert_eq!(
        operation["documentation"]["response_descriptions"],
        json!({"200":"Entries returned","403":"Deployment capability is unavailable","default":"Other documented failure"})
    );
    assert_eq!(
        operation["documentation"]["extensions"],
        json!({"x-required-scope":"inventory:inspect","x-unrelated-vendor":extension})
    );
    let encoded = descriptor.to_string();
    for excluded in [
        base.as_str(),
        "synthetic-documentation-key",
        envelope.id.as_str(),
        "reviewed_reads",
    ] {
        assert!(
            !encoded.contains(excluded),
            "descriptor leaked configured transport state"
        );
    }
    server.abort();
}

#[tokio::test]
async fn unreviewed_get_retains_documentation_but_still_requires_native_approval() {
    assert_catalog_documentation(false).await;
}

#[tokio::test]
async fn reviewed_get_retains_the_same_documentation_without_extra_product_calls() {
    assert_catalog_documentation(true).await;
}
