//! HTTP rejection evidence must survive the same native read interface as API data.
use super::*;
use crate::vault::InMemoryKeyringStore;
use axum::{
    http::{HeaderMap, StatusCode, Uri},
    Json, Router,
};

#[tokio::test]
async fn forbidden_read_preserves_server_reason_without_exposing_credentials_or_guessing_cause() {
    assert_forbidden_evidence("synthetic-diagnostic-key", false).await;
}

#[tokio::test]
async fn numeric_credential_echo_in_json_error_is_redacted_too() {
    for key in ["123456", "true", "null"] {
        assert_forbidden_evidence(key, false).await;
        assert_forbidden_evidence(key, true).await;
    }
}

async fn assert_forbidden_evidence(key: &'static str, plain: bool) {
    use axum::{http::header::CONTENT_TYPE, response::IntoResponse};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
                let observed = observed.clone();
                async move {
                    observed.lock().push(uri.to_string());
                    assert_eq!(headers.get("X-Diagnostic-Key").unwrap(), key);
                    if uri.path() == "/health" {
                        (StatusCode::OK, Json(json!({"ok":true}))).into_response()
                    } else if plain {
                        (StatusCode::FORBIDDEN, [(CONTENT_TYPE, "text/plain")], key).into_response()
                    } else {
                        (
                            StatusCode::FORBIDDEN,
                            Json(json!({
                                "message":"Feature is not enabled for this deployment",
                                "code":"FEATURE_UNAVAILABLE",
                                "details":format!("Credential echo {key}"),
                                "token":"unrelated-server-issued-token",
                                "X-Diagnostic-Key":key,
                                "scalar_echo":serde_json::from_str::<Value>(key).ok()
                            })),
                        )
                            .into_response()
                    }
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
            "Diagnostic fixture",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Diagnostic fixture",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let runtime = Runtime::new(db, vault).unwrap();
    let mut definition = import_openapi(&json!({
        "openapi":"3.0.3","info":{"title":"HTTP evidence fixture","version":"1"},
        "servers":[{"url":base}],
        "components":{"securitySchemes":{"key":{"type":"apiKey","in":"header","name":"X-Diagnostic-Key"}}},
        "security":[{"key":[]}],
        "paths":{
            "/health":{"get":{"operationId":"health"}},
            "/roles":{"get":{"operationId":"roles"}}
        }
    }).to_string()).unwrap();
    for operation in definition["operations"].as_array_mut().unwrap() {
        operation["read_only"] = json!(true);
    }
    definition["test_operation"] = json!("health");
    let record = runtime.save(None, definition).unwrap();
    runtime
        .configure(
            &record.id,
            json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health","roles"]}),
            json!({"schemes":{"key":{"api_key":key}}}),
        )
        .unwrap();
    runtime.test_connection(&record.id).await.unwrap();
    runtime.activate(&record.id).unwrap();
    let binding = runtime.bind(&record.id).unwrap();
    let error = runtime
        .read(&binding, "roles", json!({}))
        .await
        .unwrap_err();
    assert!(error.contains("HTTP 403"), "{error}");
    if !plain {
        assert!(
            error.contains("Feature is not enabled for this deployment"),
            "server diagnosis was discarded: {error}"
        );
        assert!(error.contains("FEATURE_UNAVAILABLE"), "{error}");
    }
    assert!(error.contains("[REDACTED]"), "{error}");
    assert!(!error.contains(key), "{error}");
    assert!(!error.contains("unrelated-server-issued-token"), "{error}");
    assert_eq!(
        *requests.lock(),
        vec!["/health", "/roles"],
        "no automatic retry or permission-changing call"
    );
    server.abort();
}

#[tokio::test]
async fn error_details_are_bounded_without_partial_disclosure_and_approved_requests_never_retry() {
    use axum::{body::Body, http::header::CONTENT_TYPE, response::IntoResponse};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let reply = Arc::new(Mutex::new((
        "text/plain",
        vec![b"Forbidden".to_vec()],
        true,
    )));
    let current = reply.clone();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(move |uri: Uri| {
                let current = current.clone();
                let observed = observed.clone();
                async move {
                    observed.lock().push(uri.to_string());
                    if uri.path() == "/health" {
                        return Json(json!({"ok":true})).into_response();
                    }
                    let (mime, chunks, fixed) = current.lock().clone();
                    let body = if fixed {
                        Body::from(chunks.concat())
                    } else {
                        Body::from_stream(futures::stream::iter(
                            chunks.into_iter().map(Ok::<_, std::io::Error>),
                        ))
                    };
                    (StatusCode::FORBIDDEN, [(CONTENT_TYPE, mime)], body).into_response()
                }
            }),
        )
        .await
        .unwrap();
    });
    let runtime = Runtime::new(
        Arc::new(Mutex::new(
            crate::db::open_and_migrate(std::path::Path::new(":memory:")).unwrap(),
        )),
        Arc::new(VaultState::new(
            Arc::new(InMemoryKeyringStore::new()),
            Duration::from_secs(600),
        )),
    )
    .unwrap();
    let mut definition = import_openapi(
        &json!({
            "openapi":"3.0.3","info":{"title":"Bounded HTTP error fixture","version":"1"},
            "servers":[{"url":base}],"security":[],"paths":{
                "/health":{"get":{"operationId":"health"}},
                "/write":{"post":{"operationId":"write"}}
            }
        })
        .to_string(),
    )
    .unwrap();
    for operation in definition["operations"].as_array_mut().unwrap() {
        operation["read_only"] = json!(operation["id"] == "health");
    }
    definition["test_operation"] = json!("health");
    let record = runtime.save(None, definition).unwrap();
    runtime
        .configure(&record.id, json!({"reviewed_reads":["health"]}), json!({}))
        .unwrap();
    runtime.test_connection(&record.id).await.unwrap();
    runtime.activate(&record.id).unwrap();
    let binding = runtime.bind(&record.id).unwrap();
    let oversized = [b"do-not-leak".to_vec(), vec![b'x'; 8192]].concat();
    for (mime, chunks, fixed, expected) in [
        (
            "text/plain",
            vec![b"Denied by policy".to_vec()],
            true,
            "Denied by policy",
        ),
        (
            "application/json",
            vec![b"Malformed upstream reply".to_vec()],
            true,
            "Malformed upstream reply",
        ),
        (
            "application/octet-stream",
            vec![vec![255, 0, 254]],
            true,
            "binary response details omitted",
        ),
        ("text/plain", vec![oversized.clone()], true, "exceeds 8 KiB"),
        (
            "text/plain",
            vec![oversized[..8190].to_vec(), oversized[8190..].to_vec()],
            false,
            "exceeds 8 KiB",
        ),
    ] {
        *reply.lock() = (mime, chunks, fixed);
        let count = requests.lock().len();
        let error = runtime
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
            error.contains("HTTP 403") && error.contains(expected),
            "{error}"
        );
        assert!(
            error.contains("outcome is uncertain after dispatch")
                && error.contains("No automatic retry"),
            "{error}"
        );
        assert!(
            !error.contains("do-not-leak"),
            "oversize error leaked a partial prefix: {error}"
        );
        assert!(error.len() <= 17 * 1024);
        assert_eq!(requests.lock().len(), count + 1);
    }
    server.abort();
}
