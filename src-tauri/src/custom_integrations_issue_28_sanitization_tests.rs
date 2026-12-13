//! Authentication never changes the public approval snapshot or escapes via echoes.
use super::*;
use crate::vault::InMemoryKeyringStore;
use axum::{
    body::Bytes,
    http::{Method, StatusCode, Uri},
    Json, Router,
};
use std::sync::atomic::AtomicU16;

#[tokio::test]
async fn query_key_is_native_only_after_approval_and_raw_form_encoded_echoes_are_redacted() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let received = Arc::new(Mutex::new(Vec::new()));
    let status = Arc::new(AtomicU16::new(200));
    let (seen, http_status) = (received.clone(), status.clone());
    let router=Router::new().fallback(move|method:Method,uri:Uri,body:Bytes|{let(seen,http_status)=(seen.clone(),http_status.clone());async move{
        let url=url::Url::parse(&format!("http://fixture{uri}")).unwrap();
        let query=url.query_pairs().into_owned().collect::<std::collections::BTreeMap<_,_>>();
        seen.lock().push(json!({"method":method.as_str(),"target":uri.to_string(),"body":String::from_utf8_lossy(&body)}));
        (StatusCode::from_u16(http_status.load(Ordering::SeqCst)).unwrap(),Json(json!({"ok":true,"wire_target":uri.to_string(),"percent_target":uri.to_string().replace('+',"%20"),"access_key":query.get("access_key"),"raw_echo":query.get("access_key")})))
    }});
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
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
            "Query key",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Query key",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(db, vault).unwrap();
    let key = "native key&=+";
    let encoded = "native+key%26%3D%2B";
    let mut draft=import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Query key fixture","version":"1"},"servers":[{"url":origin}],
        "components":{"securitySchemes":{"queryKey":{"type":"apiKey","in":"query","name":"access_key"}}},"security":[{"queryKey":[]}],
        "paths":{"/health":{"get":{"operationId":"health"}},"/things":{"post":{"operationId":"create","requestBody":{"content":{"application/json":{"schema":{"type":"object"}}}}}}}}).to_string()).unwrap();
    for op in draft["operations"].as_array_mut().unwrap() {
        op["read_only"] = json!(op["method"] == "GET");
    }
    draft["test_operation"] = json!("health");
    let id = rt.save(None, draft).unwrap().id;
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"]}),
        json!({"schemes":{"queryKey":{"api_key":key}}}),
    )
    .unwrap();
    let tested = rt.test_connection(&id).await.unwrap();
    assert!(!tested.to_string().contains(key));
    assert!(
        !tested.to_string().contains(encoded),
        "native URL-form encoding must be sanitized"
    );
    assert!(
        !tested.to_string().contains("native%20key%26%3D%2B"),
        "equivalent RFC3986 percent-space encoding must also be sanitized"
    );
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    let count = received.lock().len();
    let denied = rt
        .request_change(
            &binding,
            "create",
            json!({"body":{"name":"canonical-change"}}),
            Duration::from_secs(30),
            |preview| async move {
                let json = serde_json::to_string(&preview).unwrap();
                assert!(!json.contains(key) && !json.contains(encoded));
                assert!(
                    !preview.url.contains("access_key")
                        && preview.query.get("access_key").is_none()
                );
                Ok(ApprovalDecision::Reject)
            },
        )
        .await;
    assert!(denied.is_err());
    assert_eq!(received.lock().len(), count);
    let accepted = rt
        .request_change(
            &binding,
            "create",
            json!({"body":{"name":"canonical-change"}}),
            Duration::from_secs(30),
            |preview| async move {
                assert!(!preview.url.contains("access_key"));
                assert_eq!(preview.body, json!({"name":"canonical-change"}));
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap();
    assert!(!accepted.to_string().contains(encoded));
    assert_eq!(received.lock().len(), count + 1);
    assert_eq!(
        received.lock().last().unwrap()["target"],
        format!("/things?access_key={encoded}")
    );
    assert_eq!(
        received.lock().last().unwrap()["body"],
        r#"{"name":"canonical-change"}"#
    );
    for args in [
        json!({"query":{"access_key":"model-override"}}),
        json!({"headers":{"Authorization":"model-override"}}),
        json!({"approved":true}),
        json!({"auth":{"type":"none"}}),
    ] {
        assert!(rt.read(&binding, "health", args).await.is_err());
    }
    status.store(401, Ordering::SeqCst);
    let count = received.lock().len();
    let error = rt
        .request_change(
            &binding,
            "create",
            json!({"body":{"name":"one-dispatch"}}),
            Duration::from_secs(30),
            |_| async { Ok(ApprovalDecision::Run(Value::Null)) },
        )
        .await
        .unwrap_err();
    assert!(error.contains("uncertain") && !error.contains(key) && !error.contains(encoded));
    assert_eq!(received.lock().len(), count + 1);
    server.abort();
}
