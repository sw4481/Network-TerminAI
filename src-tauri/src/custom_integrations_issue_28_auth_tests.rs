//! Public lifecycle traces: real API/token HTTP and native vault state only.
use super::*;
use crate::vault::InMemoryKeyringStore;
use axum::{
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri},
    Json, Router,
};
use std::sync::atomic::{AtomicU16, AtomicU64};

struct Api {
    origin: String,
    receipts: Arc<Mutex<Vec<Value>>>,
    token_status: Arc<AtomicU16>,
    api_status: Arc<AtomicU16>,
    lifetime: Arc<Mutex<f64>>,
    token_reply: Arc<Mutex<Option<Value>>>,
    token_gate: Arc<Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Api {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn start_api() -> Api {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let receipts = Arc::new(Mutex::new(Vec::new()));
    let token_status = Arc::new(AtomicU16::new(200));
    let api_status = Arc::new(AtomicU16::new(200));
    let lifetime = Arc::new(Mutex::new(60.));
    let token_reply = Arc::new(Mutex::new(None::<Value>));
    let gate = Arc::new(Mutex::new(
        None::<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    ));
    let count = Arc::new(AtomicU64::new(0));
    let (seen, ts, aps, life, gates, replies) = (
        receipts.clone(),
        token_status.clone(),
        api_status.clone(),
        lifetime.clone(),
        gate.clone(),
        token_reply.clone(),
    );
    let router=Router::new().fallback(move |method:Method,uri:Uri,headers:HeaderMap,body:Bytes| {
        let (seen,ts,aps,life,gates,count,replies)=(seen.clone(),ts.clone(),aps.clone(),life.clone(),gates.clone(),count.clone(),replies.clone());
        async move {
            seen.lock().push(json!({"method":method.as_str(),"target":uri.to_string(),"authorization":headers.get("authorization").and_then(|h|h.to_str().ok()),"body":String::from_utf8_lossy(&body)}));
            if uri.path()=="/token" {
                let pause={gates.lock().clone()};
                if let Some((entered,release))=pause{entered.notify_one();release.notified().await;}
                let sequence=count.fetch_add(1,Ordering::SeqCst);
                let status=StatusCode::from_u16(ts.load(Ordering::SeqCst)).unwrap();
                let mut response_headers=HeaderMap::new();
                if status.is_redirection(){response_headers.insert("location","http://169.254.169.254/forbidden".parse().unwrap());}
                let body=replies.lock().clone().unwrap_or_else(||json!({"access_token":format!("issued-native-token-{sequence}"),"token_type":"Bearer","expires_in":*life.lock(),"scope":"inventory:read","client_secret":"native-secret","refresh_token":"never-use-refresh"}));
                (status,response_headers,Json(body))
            } else {
                (StatusCode::from_u16(aps.load(Ordering::SeqCst)).unwrap(),HeaderMap::new(),Json(json!({"ok":true,"echo":headers.get("authorization").and_then(|h|h.to_str().ok()),"client_secret":"native-secret","client_id":"native-client"})))
            }
        }
    });
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    Api {
        origin,
        receipts,
        token_status,
        api_status,
        lifetime,
        token_reply,
        token_gate: gate,
        task,
    }
}
fn runtime() -> (Runtime, Arc<VaultState>, String) {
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
            "Auth lifecycle",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Auth lifecycle",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    (Runtime::new(db, vault.clone()).unwrap(), vault, envelope.id)
}
fn oauth_document(api: &str, token: &str) -> Value {
    let mut draft=import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Native OAuth fixture","version":"1"},"servers":[{"url":api}],
        "components":{"securitySchemes":{"oauth":{"type":"oauth2","flows":{"clientCredentials":{"tokenUrl":token,"scopes":{"inventory:read":"Read inventory"}}}}}},"security":[{"oauth":["inventory:read"]}],
        "paths":{"/health":{"get":{"operationId":"health"}},"/things":{"post":{"operationId":"create","requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object","properties":{"name":{"type":"string"}}}}}}}}}}).to_string()).unwrap();
    for op in draft["operations"].as_array_mut().unwrap() {
        op["read_only"] = json!(op["method"] == "GET");
    }
    draft["test_operation"] = json!("health");
    draft
}
fn values(envelope: &str, token: &str, mode: &str) -> Value {
    json!({"vault_envelope_id":envelope,"reviewed_reads":["health"],"auth":{"oauth":{"oauth":{"token_url":token,"client_auth":mode,"scopes":["inventory:read"],"reviewed":true}}}})
}
fn credentials() -> Value {
    json!({"schemes":{"oauth":{"client_id":"native-client","client_secret":"native-secret"}}})
}

#[tokio::test]
async fn oauth_basic_and_form_acquire_per_dispatch_and_redact_every_token_echo() {
    let api = start_api().await;
    let token = start_api().await;
    let (rt, _vault, envelope) = runtime();
    for mode in ["basic", "form"] {
        let token_url = format!("{}/token", token.origin);
        let id = rt
            .save(None, oauth_document(&api.origin, &token_url))
            .unwrap()
            .id;
        let mut config = values(&envelope, &token_url, mode);
        config["auth"]["oauth"]["oauth"]["reviewed"] = json!(false);
        assert!(rt.configure(&id, config.clone(), credentials()).is_err());
        assert!(token.receipts.lock().is_empty() || mode == "form");
        config["auth"]["oauth"]["oauth"]["reviewed"] = json!(true);
        rt.configure(&id, config, credentials()).unwrap();
        rt.test_connection(&id).await.unwrap();
        rt.activate(&id).unwrap();
        let binding = rt.bind(&id).unwrap();
        for _ in 0..2 {
            let result = rt.read(&binding, "health", json!({})).await.unwrap();
            let public = result.to_string();
            assert!(
                !public.contains("issued-native-token")
                    && !public.contains("native-secret")
                    && !public.contains("native-client")
            );
        }
        let receipt = token.receipts.lock().last().unwrap().clone();
        assert_eq!(receipt["method"], "POST");
        let form = url::form_urlencoded::parse(receipt["body"].as_str().unwrap().as_bytes())
            .into_owned()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(form["grant_type"], "client_credentials");
        assert_eq!(form["scope"], "inventory:read");
        if mode == "basic" {
            assert!(receipt["authorization"]
                .as_str()
                .unwrap()
                .starts_with("Basic "));
            assert!(!form.contains_key("client_secret"));
        } else {
            assert!(receipt["authorization"].is_null());
            assert_eq!(form["client_id"], "native-client");
            assert_eq!(form["client_secret"], "native-secret");
        }
        let public = serde_json::to_string(&rt.list().unwrap()).unwrap()
            + &rt.descriptor(&binding).unwrap().to_string();
        assert!(
            !public.contains("native-secret")
                && !public.contains("native-client")
                && !public.contains("issued-native-token")
        );
    }
    assert_eq!(api.receipts.lock().len(), 6);
    assert_eq!(token.receipts.lock().len(), 6);
    let issued = api
        .receipts
        .lock()
        .iter()
        .map(|r| r["authorization"].as_str().unwrap().to_owned())
        .collect::<HashSet<_>>();
    assert_eq!(issued.len(), 6);
}

#[tokio::test]
async fn oauth_expiry_redirect_and_unauthorized_mutation_never_forward_or_replay() {
    let api = start_api().await;
    let token = start_api().await;
    let (rt, _vault, envelope) = runtime();
    let token_url = format!("{}/token", token.origin);
    let id = rt
        .save(None, oauth_document(&api.origin, &token_url))
        .unwrap()
        .id;
    rt.configure(&id, values(&envelope, &token_url, "basic"), credentials())
        .unwrap();
    for lifetime in [0., -1., 1e-9] {
        *token.lifetime.lock() = lifetime;
        assert!(rt.test_connection(&id).await.is_err());
        assert!(api.receipts.lock().is_empty());
    }
    *token.lifetime.lock() = 60.;
    for invalid in [
        json!({"access_token":"native-secret","token_type":"Basic","expires_in":60}),
        json!({"access_token":"native-secret","token_type":"Bearer","expires_in":"60"}),
        json!({"access_token":"native-secret","token_type":"Bearer","expires_in":60,"scope":"inventory:read unapproved"}),
        json!({"token_type":"Bearer","expires_in":60,"client_secret":"native-secret"}),
    ] {
        *token.token_reply.lock() = Some(invalid);
        let error = rt.test_connection(&id).await.unwrap_err();
        assert!(!error.contains("native-secret"));
        assert!(api.receipts.lock().is_empty());
    }
    *token.token_reply.lock() = None;
    token.token_status.store(307, Ordering::SeqCst);
    assert!(rt.test_connection(&id).await.is_err());
    assert!(api.receipts.lock().is_empty());
    token.token_status.store(200, Ordering::SeqCst);
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    api.receipts.lock().clear();
    token.receipts.lock().clear();
    api.api_status.store(401, Ordering::SeqCst);
    let binding = rt.bind(&id).unwrap();
    let result = rt
        .request_change(
            &binding,
            "create",
            json!({"body":{"name":"one"}}),
            Duration::from_secs(30),
            |preview| async move {
                assert!(!serde_json::to_string(&preview)
                    .unwrap()
                    .contains("native-secret"));
                Ok(ApprovalDecision::Run(Value::Null))
            },
        )
        .await
        .unwrap_err();
    assert!(result.contains("uncertain") && result.contains("No automatic retry"));
    assert_eq!(api.receipts.lock().len(), 1);
    assert_eq!(token.receipts.lock().len(), 1);
}

#[tokio::test]
async fn native_reconfiguration_or_stop_during_token_io_prevents_api_and_test_authority() {
    let api = start_api().await;
    let token = start_api().await;
    let (rt, _vault, envelope) = runtime();
    let token_url = format!("{}/token", token.origin);
    let config = values(&envelope, &token_url, "form");
    let id = rt
        .save(None, oauth_document(&api.origin, &token_url))
        .unwrap()
        .id;
    rt.configure(&id, config.clone(), credentials()).unwrap();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *token.token_gate.lock() = Some((entered.clone(), release.clone()));
    let task_rt = rt.clone();
    let task_id = id.clone();
    let task = tokio::spawn(async move { task_rt.test_connection(&task_id).await });
    entered.notified().await;
    rt.configure(
        &id,
        config.clone(),
        json!({"schemes":{"oauth":{"client_id":"","client_secret":""}}}),
    )
    .unwrap();
    release.notify_one();
    assert!(task.await.unwrap().is_err());
    assert!(api.receipts.lock().is_empty());
    assert!(!rt.list().unwrap()[0].tested);
    *token.token_gate.lock() = None;
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let binding = rt.bind_with_cancel(&id, cancelled.clone()).unwrap();
    api.receipts.lock().clear();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *token.token_gate.lock() = Some((entered.clone(), release.clone()));
    let task_rt = rt.clone();
    let task = tokio::spawn(async move { task_rt.read(&binding, "health", json!({})).await });
    entered.notified().await;
    cancelled.store(true, Ordering::Release);
    release.notify_one();
    assert!(task.await.unwrap().is_err());
    assert!(api.receipts.lock().is_empty());
}
