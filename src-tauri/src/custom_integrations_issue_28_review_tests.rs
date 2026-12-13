//! Public recording regressions for the four independent auth review findings.
use super::*;
use crate::{commands::AppState, vault::InMemoryKeyringStore};
use axum::{
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};

async fn recorder(
    expected_oauth: Option<(String, String)>,
) -> (String, Arc<Mutex<Vec<Value>>>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let receipts = Arc::new(Mutex::new(Vec::new()));
    let seen = receipts.clone();
    let token_header = Arc::new(Mutex::new(String::new()));
    let router=Router::new().fallback(move|method:Method,uri:Uri,headers:HeaderMap,body:Bytes|{
        let(seen,expected,token_header)=(seen.clone(),expected_oauth.clone(),token_header.clone());async move{
            let header_values=headers.iter().map(|(n,v)|(n.to_string(),v.to_str().unwrap_or("").to_owned())).collect::<std::collections::BTreeMap<_,_>>();
            seen.lock().push(json!({"method":method.as_str(),"target":uri.to_string(),"headers":header_values,"body":String::from_utf8_lossy(&body)}));
            if uri.path()=="/token"{
                let raw=headers.get("authorization").and_then(|v|v.to_str().ok()).unwrap_or("").to_owned();
                *token_header.lock()=raw.clone();
                let pair=raw.strip_prefix("Basic ").and_then(|v|STANDARD.decode(v).ok()).and_then(|v|String::from_utf8(v).ok());
                let parsed=pair.and_then(|v|v.split_once(':').map(|(a,b)|(a.to_owned(),b.to_owned()))).map(|(a,b)|{
                    let component=|s:String|url::form_urlencoded::parse(format!("v={s}").as_bytes()).next().unwrap().1.into_owned();
                    (component(a),component(b))
                });
                if parsed!=expected{return(StatusCode::UNAUTHORIZED,Json(json!({"error":"client authentication components did not round-trip"})));}
                return(StatusCode::OK,Json(json!({"access_token":"review-access-token","token_type":"Bearer","expires_in":60})));
            }
            if headers.contains_key("x-special-auth") && headers.get("x-tenant").and_then(|v|v.to_str().ok())!=Some("review-blue"){
                return(StatusCode::BAD_REQUEST,Json(json!({"error":"required business tenant missing"})));
            }
            let url=url::Url::parse(&format!("http://fixture{uri}")).unwrap();let query=url.query_pairs().into_owned().collect::<std::collections::BTreeMap<_,_>>();
            let mixed=query.get("review_key").is_some_and(|v|v=="k~a*b c");
            (StatusCode::OK,Json(json!({"ok":true,"raw_key":query.get("review_key"),"form_echo":uri.to_string(),"normalized_form_echo":uri.to_string().replace('+',"%20"),"rfc_echo":if mixed{"k~a%2Ab%20c"}else{""},"oauth_basic_echo":token_header.lock().clone()})))
        }
    });
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (origin, receipts, task)
}
fn setup() -> (Runtime, String) {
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
            "Review regressions",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Review regressions",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    (Runtime::new(db, vault).unwrap(), envelope.id)
}
fn document(origin: &str, scheme: Value) -> Value {
    let mut source = json!({"openapi":"3.0.3","info":{"title":"Auth review","version":"1"},"servers":[{"url":origin}],"components":{"securitySchemes":{"auth":scheme}},"security":[{"auth":[]}],
        "paths":{"/health":{"get":{"operationId":"health"}},"/create":{"post":{"operationId":"create","requestBody":{"content":{"application/json":{"schema":{"type":"object"}}}}}}}});
    if source["components"]["securitySchemes"]["auth"]["type"] == "apiKey" {
        let auth = &source["components"]["securitySchemes"]["auth"];
        let parameter = json!({"in":auth["in"],"name":auth["name"],"schema":{"type":"string","default":"doc-owned-auth-default"}});
        source["paths"]["/health"]["get"]["parameters"] = json!([parameter]);
    }
    let mut draft = import_openapi(&source.to_string()).unwrap();
    for op in draft["operations"].as_array_mut().unwrap() {
        op["read_only"] = json!(op["id"] == "health");
    }
    draft["test_operation"] = json!("health");
    draft
}
#[tokio::test]
async fn mixed_rfc3986_key_echo_and_public_preview_never_expose_secret_but_wire_is_unchanged() {
    let (origin, received, server) = recorder(None).await;
    let (rt, envelope) = setup();
    let id = rt
        .save(
            None,
            document(
                &origin,
                json!({"type":"apiKey","in":"query","name":"review_key"}),
            ),
        )
        .unwrap()
        .id;
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope,"reviewed_reads":["health"]}),
        json!({"schemes":{"auth":{"api_key":"k~a*b c"}}}),
    )
    .unwrap();
    let result = rt.test_connection(&id).await.unwrap();
    for secret in ["k~a*b c", "k%7Ea*b+c", "k%7Ea*b%20c", "k~a%2Ab%20c"] {
        assert!(
            !result.to_string().contains(secret),
            "remote secret representation escaped native redaction"
        );
    }
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    rt.request_change(
        &binding,
        "create",
        json!({"body":{"note":"k~a%2Ab%20c","normalized_form_note":"k%7Ea*b%20c"}}),
        Duration::from_secs(30),
        |preview| async move {
            for secret in ["k~a*b c", "k%7Ea*b+c", "k%7Ea*b%20c", "k~a%2Ab%20c"] {
                assert!(!serde_json::to_string(&preview).unwrap().contains(secret));
            }
            Ok(ApprovalDecision::Run(Value::Null))
        },
    )
    .await
    .unwrap();
    assert_eq!(
        received.lock().last().unwrap()["target"],
        "/create?review_key=k%7Ea*b+c"
    );
    assert_eq!(
        received.lock().last().unwrap()["body"],
        serde_json::to_string(&json!({"note":"k~a%2Ab%20c","normalized_form_note":"k%7Ea*b%20c"}))
            .unwrap()
    );
    server.abort();
}

#[tokio::test]
async fn oauth_basic_encodes_each_component_before_base64_and_redacts_actual_encoded_pair() {
    for client in ["service+blue", "service:blue"] {
        let secret = "secret%value";
        let (origin, received, server) = recorder(Some((client.into(), secret.into()))).await;
        let (rt, envelope) = setup();
        let token_url = format!("{origin}/token");
        let id=rt.save(None,document(&origin,json!({"type":"oauth2","flows":{"clientCredentials":{"tokenUrl":token_url,"scopes":{}}}}))).unwrap().id;
        rt.configure(&id,json!({"vault_envelope_id":envelope,"reviewed_reads":["health"],"auth":{"oauth":{"auth":{"token_url":token_url,"client_auth":"basic","scopes":[],"reviewed":true}}}}),json!({"schemes":{"auth":{"client_id":client,"client_secret":secret}}})).unwrap();
        let result = rt.test_connection(&id).await.unwrap();
        let encoded_id = if client.contains('+') {
            "service%2Bblue"
        } else {
            "service%3Ablue"
        };
        let expected = format!(
            "Basic {}",
            STANDARD.encode(format!("{encoded_id}:secret%25value"))
        );
        assert_eq!(received.lock()[0]["headers"]["authorization"], expected);
        assert!(
            !result
                .to_string()
                .contains(expected.strip_prefix("Basic ").unwrap()),
            "actual OAuth Basic encoding must be part of redaction material"
        );
        assert_eq!(
            received.lock()[1]["headers"]["authorization"],
            "Bearer review-access-token"
        );
        server.abort();
    }
}

#[tokio::test]
async fn declared_dotted_query_and_header_key_names_are_native_owned_and_not_model_overrides() {
    for (location, name) in [("query", "api.key"), ("header", "X.Api.Key")] {
        let (origin, received, server) = recorder(None).await;
        let (rt, envelope) = setup();
        let draft = document(&origin, json!({"type":"apiKey","in":location,"name":name}));
        let id = rt.save(None, draft).unwrap().id;
        rt.configure(
            &id,
            json!({"vault_envelope_id":envelope,"reviewed_reads":["health"]}),
            json!({"schemes":{"auth":{"api_key":"review-native-key"}}}),
        )
        .unwrap();
        rt.test_connection(&id).await.unwrap();
        rt.activate(&id).unwrap();
        let binding = rt.bind(&id).unwrap();
        rt.read(&binding, "health", json!({})).await.unwrap();
        assert!(rt.descriptor(&binding).unwrap()["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == "health")
            .unwrap()["parameters"]
            .as_array()
            .unwrap()
            .is_empty());
        let last = received.lock().last().unwrap().clone();
        if location == "header" {
            assert_eq!(last["headers"]["x.api.key"], "review-native-key");
        } else {
            assert_eq!(last["target"], "/health?api.key=review-native-key");
        }
        let before = received.lock().len();
        let field = if location == "header" {
            "headers"
        } else {
            "query"
        };
        let mut args = json!({});
        args[field] = json!({(name):"model-override"});
        assert!(rt.read(&binding, "health", args).await.is_err());
        assert_eq!(received.lock().len(), before);
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the synced Python model-boundary tracer; run with --include-ignored"]
async fn unsupported_mtls_alternative_has_no_http_carrier_and_preserves_required_business_tenant() {
    let (origin, received, server) = recorder(None).await;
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
    let observations = directory.path().join("model.jsonl");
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
            observations.to_string_lossy().into_owned(),
        ],
    ));
    let source = json!({"openapi":"3.0.3","info":{"title":"Carrier ownership","version":"1"},"servers":[{"url":origin}],"components":{"securitySchemes":{"mtls":{"type":"mutualTLS"},"key":{"type":"apiKey","in":"header","name":"X-Special-Auth"}}},"security":[{"mtls":[]},{"key":[]}],"paths":{"/health":{"get":{"operationId":"health","parameters":[{"in":"header","name":"X-Special-Auth","schema":{"type":"string","default":"doc-owned-auth-default"}},{"in":"header","name":"X-Tenant","required":true,"schema":{"type":"string","default":"review-blue"}}]}}}});
    let result = builder::build(
        &state,
        None,
        None,
        "Keep all declared operations".into(),
        vec![json!({"name":"carriers.json","text":source.to_string()})],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "completed");
    let fields = result["definition"]["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0]["source_id"], "header:X-Tenant");
    let observed = std::fs::read_to_string(&observations).unwrap();
    assert!(observed.contains("review-blue") && !observed.contains("doc-owned-auth-default"));
    let envelope = state
        .vault
        .store
        .create_envelope(
            &state.db.lock(),
            "Carrier credentials",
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
            "Carrier credentials",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let id = result["record"]["id"].as_str().unwrap();
    let mut draft = result["definition"].clone();
    draft["operations"][0]["read_only"] = json!(true);
    rt.save(Some(id.into()), draft).unwrap();
    let config = json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"],"settings":{"header:X-Tenant":"review-blue"},"auth":{"selections":{"health":1}}});
    rt.configure(
        id,
        config,
        json!({"schemes":{"key":{"api_key":"review-native-key"}}}),
    )
    .unwrap();
    rt.test_connection(id).await.unwrap();
    rt.activate(id).unwrap();
    let binding = rt.bind(id).unwrap();
    rt.read(&binding, "health", json!({})).await.unwrap();
    assert_eq!(
        received.lock().last().unwrap()["headers"]["x-tenant"],
        "review-blue"
    );
    assert_eq!(
        received.lock().last().unwrap()["headers"]["x-special-auth"],
        "review-native-key"
    );
    server.abort();
}
