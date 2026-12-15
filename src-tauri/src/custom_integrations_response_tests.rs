//! Response contracts are verified through import, lifecycle, and observed HTTP.
use super::*;
use crate::vault::InMemoryKeyringStore;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn json_api_html_fallback_cannot_pass_test_or_preserve_an_old_activation_receipt() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let reply = Arc::new(Mutex::new(("application/json", "{\"roles\":[]}")));
    let response = reply.clone();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 2048];
            loop {
                let n = socket.read(&mut buffer).await.unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..n]);
                if request.windows(4).any(|part| part == b"\r\n\r\n") {
                    break;
                }
            }
            observed.lock().push(String::from_utf8(request).unwrap());
            let (mime, body) = *response.lock();
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        }
    });
    let mut definition = import_openapi(&json!({
        "openapi":"3.0.3", "info":{"title":"Response fixture","version":"1"},
        "servers":[{"url":base}], "security":[],
        "paths":{"/roles":{"get":{"operationId":"roles","responses":{
            "200":{"description":"Role data","content":{"application/json":{"schema":{"type":"object"}}}},
            "401":{"description":"Login","content":{"text/html":{"schema":{"type":"string"}}}}
        }}}}
    }).to_string()).unwrap();
    definition["operations"][0]["read_only"] = json!(true);
    definition["test_operation"] = json!("roles");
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
    let draft = runtime.save(None, definition).unwrap();
    runtime
        .configure(&draft.id, json!({"reviewed_reads":["roles"]}), json!({}))
        .unwrap();
    let receipt = runtime.test_candidate(&draft.id).await.unwrap();
    runtime
        .activate_checked(
            &draft.id,
            receipt["revision"].as_u64().unwrap(),
            receipt["test_receipt"].as_str().unwrap(),
        )
        .unwrap();
    let binding = runtime.bind(&draft.id).unwrap();
    assert_eq!(
        runtime.read(&binding, "roles", json!({})).await.unwrap(),
        json!({"roles":[]})
    );

    *reply.lock() = (
        "text/html; charset=utf-8",
        "<!DOCTYPE html><title>Workflow editor</title><div id=app></div>",
    );
    let result = runtime.test_candidate(&draft.id).await;
    assert!(result.is_err(), "a successful HTTP status with editor HTML must not verify a documented JSON API: {result:?}");
    let error = result.unwrap_err();
    assert!(error.contains("documented response media type"), "{error}");
    assert!(
        !runtime
            .list()
            .unwrap()
            .iter()
            .find(|record| record.id == draft.id)
            .unwrap()
            .tested
    );
    assert!(runtime
        .activate_checked(
            &draft.id,
            receipt["revision"].as_u64().unwrap(),
            receipt["test_receipt"].as_str().unwrap()
        )
        .is_err());
    assert!(
        runtime.read(&binding, "roles", json!({})).await.is_err(),
        "active reads must not report HTML as role data either"
    );
    assert!(requests
        .lock()
        .iter()
        .all(|request| request.starts_with("GET /roles HTTP/1.1\r\n")));
    assert_eq!(requests.lock().len(), 4, "no automatic retries");
    server.abort();
}

#[tokio::test]
async fn empty_html_is_rejected_but_undeclared_success_media_does_not_inherit_error_types() {
    use axum::{http::header::CONTENT_TYPE, Router};
    let mut outcomes = Vec::new();
    for (json_declared, actual, body) in [(true, "text/html", ""), (false, "text/plain", "healthy")]
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().fallback(move || async move { ([(CONTENT_TYPE, actual)], body) }),
            )
            .await
            .unwrap();
        });
        let mut success = json!({"description":"Healthy"});
        if json_declared {
            success["content"] = json!({"application/json":{}});
        }
        let mut definition = import_openapi(
            &json!({
                "openapi":"3.0.3","info":{"title":"Status response fixture","version":"1"},
                "servers":[{"url":base}],"security":[],
                "paths":{"/health":{"get":{"operationId":"health","responses":{
                    "200":success,"400":{"description":"Error","content":{"application/json":{}}}
                }}}}
            })
            .to_string(),
        )
        .unwrap();
        definition["operations"][0]["read_only"] = json!(true);
        definition["test_operation"] = json!("health");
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
        let record = runtime.save(None, definition).unwrap();
        runtime
            .configure(&record.id, json!({"reviewed_reads":["health"]}), json!({}))
            .unwrap();
        outcomes.push(runtime.test_connection(&record.id).await.is_ok());
        server.abort();
    }
    assert_eq!(outcomes, vec![false, true], "empty HTML is incompatible with JSON; absent success content must not inherit a JSON error contract");
}

#[tokio::test]
async fn approved_write_response_mismatch_reports_uncertain_outcome_without_retry() {
    use axum::{
        http::{header::CONTENT_TYPE, Method, Uri},
        Router,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().fallback(move |method: Method, uri: Uri| {
                let observed = observed.clone();
                async move {
                    observed.lock().push(format!("{method} {uri}"));
                    if uri.path() == "/health" {
                        ([(CONTENT_TYPE, "application/json")], "{\"ok\":true}")
                    } else {
                        ([(CONTENT_TYPE, "text/html")], "<html>Editor</html>")
                    }
                }
            }),
        )
        .await
        .unwrap();
    });
    let mut definition = import_openapi(&json!({
        "openapi":"3.0.3","info":{"title":"Write response fixture","version":"1"},
        "servers":[{"url":base}],"security":[],"paths":{
            "/health":{"get":{"operationId":"health","responses":{"200":{"description":"Healthy","content":{"application/json":{}}}}}},
            "/write":{"post":{"operationId":"write","responses":{"200":{"description":"Changed","content":{"application/json":{}}}}}}
        }
    }).to_string()).unwrap();
    for operation in definition["operations"].as_array_mut().unwrap() {
        operation["read_only"] = json!(operation["id"] == "health");
    }
    definition["test_operation"] = json!("health");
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
    let record = runtime.save(None, definition).unwrap();
    runtime
        .configure(&record.id, json!({"reviewed_reads":["health"]}), json!({}))
        .unwrap();
    runtime.test_connection(&record.id).await.unwrap();
    runtime.activate(&record.id).unwrap();
    let binding = runtime.bind(&record.id).unwrap();
    let error = runtime
        .request_change(
            &binding,
            "write",
            json!({}),
            Duration::from_secs(30),
            |preview| async move {
                assert_eq!(preview.method, "POST");
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap_err();
    assert!(error.contains("documented response media type"), "{error}");
    assert!(
        error.contains("outcome is uncertain after dispatch"),
        "{error}"
    );
    assert!(error.contains("No automatic retry"), "{error}");
    assert_eq!(*requests.lock(), vec!["GET /health", "POST /write"]);
    server.abort();
}

#[tokio::test]
async fn documented_text_xml_json_ranges_and_empty_responses_preserve_native_results() {
    use axum::{
        http::{header::CONTENT_TYPE, StatusCode},
        Router,
    };
    for (status, response_key, declared, actual, body, expected) in [
        (
            200,
            "200",
            "text/html",
            "text/html; charset=utf-8",
            "<h1>Document</h1>",
            json!({"type":"text","content_type":"text/html","text":"<h1>Document</h1>"}),
        ),
        (
            200,
            "2XX",
            "text/plain",
            "text/plain",
            "healthy",
            json!({"type":"text","content_type":"text/plain","text":"healthy"}),
        ),
        (
            200,
            "default",
            "application/xml",
            "application/xml",
            "<roles/>",
            json!({"type":"xml","content_type":"application/xml","text":"<roles/>"}),
        ),
        (
            200,
            "200",
            "application/*",
            "application/vnd.example+json",
            "{\"roles\":[]}",
            json!({"roles":[]}),
        ),
        (
            204,
            "204",
            "application/json",
            "application/json",
            "",
            Value::Null,
        ),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().fallback(move || async move {
                    (
                        StatusCode::from_u16(status).unwrap(),
                        [(CONTENT_TYPE, actual)],
                        body,
                    )
                }),
            )
            .await
            .unwrap();
        });
        let mut definition = import_openapi(
            &json!({
                "openapi":"3.0.3","info":{"title":"Literal response fixture","version":"1"},
                "servers":[{"url":base}],"security":[],
                "paths":{"/health":{"get":{"operationId":"health","responses":{
                    (response_key):{"description":"Documented result","content":{(declared):{}}}
                }}}}
            })
            .to_string(),
        )
        .unwrap();
        definition["operations"][0]["read_only"] = json!(true);
        definition["test_operation"] = json!("health");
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
        let record = runtime.save(None, definition).unwrap();
        runtime
            .configure(&record.id, json!({"reviewed_reads":["health"]}), json!({}))
            .unwrap();
        assert_eq!(
            runtime.test_connection(&record.id).await.unwrap(),
            expected,
            "{declared}"
        );
        assert!(runtime.list().unwrap()[0].tested);
        server.abort();
    }
}
