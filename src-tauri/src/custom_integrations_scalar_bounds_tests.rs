//! Scalar contract regressions through native import, lifecycle, approval and HTTP.
use super::*;
use crate::vault::InMemoryKeyringStore;
use axum::{http::Uri, Json, Router};

struct Fixture {
    origin: String,
    requests: Arc<Mutex<Vec<String>>>,
    worker: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let observed = requests.clone();
        let worker = tokio::spawn(async move {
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
        Self {
            origin,
            requests,
            worker,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

fn runtime() -> Runtime {
    Runtime::new(
        Arc::new(Mutex::new(
            crate::db::open_and_migrate(std::path::Path::new(":memory:")).unwrap(),
        )),
        Arc::new(VaultState::new(
            Arc::new(InMemoryKeyringStore::new()),
            Duration::from_secs(60),
        )),
    )
    .unwrap()
}

fn document(origin: &str, schema: Value) -> Value {
    json!({"openapi":"3.0.3","info":{"title":"Scalar bounds fixture","version":"1"},
    "servers":[{"url":origin}],"security":[],"paths":{
        "/health":{"get":{"operationId":"health","responses":{"200":{"description":"Healthy","content":{"application/json":{"schema":{"type":"object"}}}}}}},
        "/users":{"get":{"operationId":"users","parameters":[{"in":"query","name":"limit","schema":schema}],
            "responses":{"200":{"description":"Users","content":{"application/json":{"schema":{"type":"object"}}}}}}}
    }})
}

fn imported(spec: &Value) -> Value {
    crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":"scalar-bounds.json","text":spec.to_string()}),
    ])
    .unwrap()["definition"]
        .clone()
}

fn operation<'a>(definition: &'a Value, id: &str) -> &'a Value {
    definition["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|operation| operation["id"] == id)
        .unwrap()
}

fn review(definition: &mut Value, ids: &[&str]) {
    for operation in definition["operations"].as_array_mut().unwrap() {
        operation["read_only"] = json!(ids.contains(&operation["id"].as_str().unwrap()));
    }
    definition["test_operation"] = json!("health");
}

async fn activate(rt: &Runtime, id: &str, reviewed: &[&str]) -> ReadBinding {
    rt.configure(id, json!({"reviewed_reads":reviewed}), json!({}))
        .unwrap();
    rt.test_connection(id).await.unwrap();
    rt.activate(id).unwrap();
    rt.bind(id).unwrap()
}

#[tokio::test]
async fn scalar_bounds_number_limits_preserve_review_and_exact_approval_before_http() {
    let fixture = Fixture::start().await;
    let schema = json!({"type":"number","default":100,"minimum":1,"maximum":250});
    let mut definition = imported(&document(&fixture.origin, schema.clone()));
    let users = operation(&definition, "users");
    assert_eq!(users["parameters"][0]["schema"], schema);
    assert!(users["unsupported_reason"].is_null(), "{users}");
    assert_eq!(users["read_only"], false, "GET is not a read-review grant");
    assert!(fixture.requests.lock().is_empty());

    review(&mut definition, &["health"]);
    let rt = runtime();
    let id = rt.save(None, definition.clone()).unwrap().id;
    let binding = activate(&rt, &id, &["health"]).await;
    let descriptor = rt.descriptor(&binding).unwrap();
    assert_eq!(operation(&descriptor, "users")["executable"], false);
    assert_eq!(operation(&descriptor, "users")["can_change"], true);
    assert!(rt.read(&binding, "users", json!({})).await.is_err());

    let before = fixture.requests.lock().len();
    assert!(rt
        .request_change(
            &binding,
            "users",
            json!({}),
            Duration::from_secs(30),
            |preview| async move {
                assert_eq!(preview.method, "GET");
                assert_eq!(preview.operation_id, "users");
                assert_eq!(preview.query, json!({"limit":"100"}));
                Ok(ApprovalDecision::Reject)
            }
        )
        .await
        .is_err());
    assert_eq!(fixture.requests.lock().len(), before);

    for (arguments, expected) in [
        (json!({}), "100"),
        (json!({"query":{"limit":1}}), "1"),
        (json!({"query":{"limit":250}}), "250"),
        (json!({"query":{"limit":249.5}}), "249.5"),
    ] {
        let expected_url = format!("{}/users?limit={expected}", fixture.origin);
        rt.request_change(
            &binding,
            "users",
            arguments,
            Duration::from_secs(30),
            |preview| async move {
                assert_eq!(preview.url, expected_url);
                assert_eq!(preview.query, json!({"limit":expected}));
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap();
        assert_eq!(
            fixture.requests.lock().last().unwrap(),
            &format!("/users?limit={expected}")
        );
    }
    for invalid in [
        json!(0),
        json!(251),
        json!(250.5),
        json!("100"),
        json!(null),
        json!(true),
    ] {
        let before = fixture.requests.lock().len();
        let result = rt
            .request_change(
                &binding,
                "users",
                json!({"query":{"limit":invalid}}),
                Duration::from_secs(30),
                |_| async {
                    panic!("invalid scalar arguments must fail before asking for approval")
                },
            )
            .await;
        assert!(result.is_err(), "accepted invalid limit {invalid}");
        assert_eq!(fixture.requests.lock().len(), before);
    }

    review(&mut definition, &["health", "users"]);
    rt.save(Some(id.clone()), definition).unwrap();
    let binding = activate(&rt, &id, &["health", "users"]).await;
    rt.read(&binding, "users", json!({"query":{"limit":250}}))
        .await
        .unwrap();
    assert_eq!(fixture.requests.lock().last().unwrap(), "/users?limit=250");
    let before = fixture.requests.lock().len();
    assert!(rt
        .read(&binding, "users", json!({"query":{"limit":251}}))
        .await
        .is_err());
    assert_eq!(fixture.requests.lock().len(), before);
}

#[test]
fn scalar_bounds_malformed_numeric_and_unimplemented_string_constraints_stay_blocked() {
    for (key, constraint) in [
        ("maximum", json!("250")),
        ("minimum", json!(false)),
        ("maximum", Value::Null),
        ("minimum", json!({})),
        ("exclusiveMaximum", json!(250)),
        ("multipleOf", json!(2)),
        ("minLength", json!(1)),
        ("maxLength", json!(20)),
        ("pattern", json!("^[a-z]+$")),
    ] {
        let mut schema = json!({"type":if ["minLength", "maxLength", "pattern"].contains(&key) {"string"} else {"number"}});
        schema[key] = constraint;
        let definition = imported(&document("https://fixture.invalid", schema.clone()));
        let users = operation(&definition, "users");
        assert_eq!(users["parameters"][0]["schema"], schema);
        assert!(
            users["unsupported_reason"].is_string(),
            "accepted unsupported {schema}"
        );
        assert_eq!(users["read_only"], false);
    }
}

#[tokio::test]
async fn scalar_bounds_swagger_normalized_bindings_cannot_discard_documented_limits() {
    let fixture = Fixture::start().await;
    let spec = json!({"swagger":"2.0","info":{"title":"Swagger scalar bounds","version":"1"},
    "schemes":["http"],"host":fixture.origin.strip_prefix("http://").unwrap(),"basePath":"/","security":[],
    "produces":["application/json"],"paths":{
        "/health":{"get":{"operationId":"health","responses":{"200":{"description":"Healthy"}}}},
        "/users":{"get":{"operationId":"users","parameters":[{"in":"query","name":"limit","type":"number","default":100,"minimum":1,"maximum":250}],"responses":{"200":{"description":"Users"}}}}
    }});
    let mut definition = imported(&spec);
    // Same native binding normalization used by Builder; no model or AppState startup.
    definition["fields"] = json!(builder::source_fields(&definition));
    review(&mut definition, &["health"]);
    let rt = runtime();
    let id = rt.save(None, definition).unwrap().id;
    assert!(
        rt.configure(
            &id,
            json!({"reviewed_reads":["health"],"settings":{"query:limit":251}}),
            json!({})
        )
        .is_err(),
        "normalization must not turn a bounded Swagger parameter into an unbounded native setting"
    );
    assert!(fixture.requests.lock().is_empty());

    let binding = activate(&rt, &id, &["health"]).await;
    rt.request_change(
        &binding,
        "users",
        json!({}),
        Duration::from_secs(30),
        |preview| async move {
            assert_eq!(preview.query, json!({"limit":"100"}));
            Ok(ApprovalDecision::Run(Value::Null))
        },
    )
    .await
    .unwrap();
    assert_eq!(fixture.requests.lock().last().unwrap(), "/users?limit=100");
    let before = fixture.requests.lock().len();
    assert!(rt
        .request_change(
            &binding,
            "users",
            json!({"query":{"limit":251}}),
            Duration::from_secs(30),
            |_| async { panic!("Swagger bounds must be enforced before approval") }
        )
        .await
        .is_err());
    assert_eq!(fixture.requests.lock().len(), before);
}

#[tokio::test]
async fn scalar_bounds_large_integer_and_mixed_float_limits_remain_exact_before_http() {
    let fixture = Fixture::start().await;
    let rt = runtime();
    for (keyword, bound, valid, invalid) in [
        (
            "maximum",
            json!(9_007_199_254_740_992_u64),
            json!(9_007_199_254_740_992_u64),
            json!(9_007_199_254_740_993_u64),
        ),
        (
            "maximum",
            json!(9_007_199_254_740_992.0),
            json!(9_007_199_254_740_992_u64),
            json!(9_007_199_254_740_993_u64),
        ),
        (
            "minimum",
            json!(-9_007_199_254_740_992.0),
            json!(-9_007_199_254_740_992_i64),
            json!(-9_007_199_254_740_993_i64),
        ),
        (
            "maximum",
            json!(u64::MAX - 1),
            json!(u64::MAX - 1),
            json!(u64::MAX),
        ),
        (
            "maximum",
            json!(9_007_199_254_740_991_u64),
            json!(9_007_199_254_740_991_u64),
            json!(9_007_199_254_740_992.0),
        ),
        (
            "minimum",
            json!(18_446_744_073_709_551_616.0),
            json!(18_446_744_073_709_551_616.0),
            json!(u64::MAX),
        ),
    ] {
        let mut schema = json!({"type":"number"});
        schema[keyword] = bound.clone();
        let mut definition = imported(&document(&fixture.origin, schema));
        assert!(operation(&definition, "users")["unsupported_reason"].is_null());
        review(&mut definition, &["health"]);
        let id = rt.save(None, definition).unwrap().id;
        let binding = activate(&rt, &id, &["health"]).await;
        let expected = valid.to_string();
        rt.request_change(
            &binding,
            "users",
            json!({"query":{"limit":valid}}),
            Duration::from_secs(30),
            |preview| async move {
                assert_eq!(preview.query, json!({"limit":expected}));
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap();
        let before = fixture.requests.lock().len();
        assert!(
            rt.request_change(
                &binding,
                "users",
                json!({"query":{"limit":invalid}}),
                Duration::from_secs(30),
                |_| async { panic!("rounded numeric limits must not reach approval") },
            )
            .await
            .is_err(),
            "accepted {invalid} outside {keyword} {bound}"
        );
        assert_eq!(fixture.requests.lock().len(), before);
    }
}
