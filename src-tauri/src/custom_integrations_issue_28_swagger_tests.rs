use super::*;
use crate::vault::InMemoryKeyringStore;
use axum::{
    body::Bytes,
    http::{HeaderMap, Method, Uri},
    Json, Router,
};

fn document(api: &str, token: &str, flow: &str) -> Value {
    let mut definition=import_openapi(&json!({"swagger":"2.0","info":{"title":"Swagger OAuth client credentials","version":"1"},
        "schemes":["http"],"host":api.strip_prefix("http://").unwrap(),"basePath":"/","produces":["application/json"],
        "securityDefinitions":{"oauth":{"type":"oauth2","flow":flow,"tokenUrl":token,"scopes":{"inventory:read":"Read inventory"}}},
        "security":[{"oauth":["inventory:read"]}],"paths":{"/health":{"get":{"operationId":"health","responses":{"200":{"description":"ok","schema":{"type":"object"}}}}}}}).to_string()).unwrap();
    definition["operations"][0]["read_only"] = json!(true);
    definition["test_operation"] = json!("health");
    definition
}
#[tokio::test]
async fn swagger_application_uses_native_client_credentials_form_without_guessing_other_flows() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let token_url = format!("{origin}/token");
    let received = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen = received.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener,Router::new().fallback(move|method:Method,uri:Uri,headers:HeaderMap,body:Bytes|{let seen=seen.clone();async move{
        seen.lock().push(json!({"method":method.as_str(),"target":uri.to_string(),"authorization":headers.get("authorization").and_then(|v|v.to_str().ok()),"content_type":headers.get("content-type").and_then(|v|v.to_str().ok()),"body":String::from_utf8_lossy(&body)}));
        Json(if uri.path()=="/token"{json!({"access_token":"swagger-native-token","token_type":"Bearer","expires_in":60,"scope":"inventory:read"})}else{json!({"ok":true})})
    }})).await.unwrap();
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
            "Swagger credentials",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Swagger credentials",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    let rt = Runtime::new(db, vault).unwrap();
    let config = json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"],"auth":{"oauth":{"oauth":{"token_url":token_url,"client_auth":"form","scopes":["inventory:read"],"reviewed":true}}}});
    let credentials = json!({"schemes":{"oauth":{"client_id":"swagger-client","client_secret":"swagger-secret"}}});
    let record = rt
        .save(None, document(&origin, &token_url, "application"))
        .unwrap();
    assert_eq!(record.authentication["schemes"][0]["type"], "oauth2");
    assert_eq!(
        record.authentication["schemes"][0]["oauth"]["scopes"],
        json!(["inventory:read"])
    );
    rt.configure(&record.id, config.clone(), credentials.clone())
        .unwrap();
    rt.test_connection(&record.id).await.unwrap();
    rt.activate(&record.id).unwrap();
    let binding = rt.bind(&record.id).unwrap();
    rt.read(&binding, "health", json!({})).await.unwrap();
    let receipts = received.lock().clone();
    assert_eq!(receipts.len(), 4);
    for receipt in receipts.iter().filter(|r| r["target"] == "/token") {
        assert_eq!(receipt["method"], "POST");
        assert_eq!(receipt["content_type"], "application/x-www-form-urlencoded");
        assert!(receipt["authorization"].is_null());
        let form = url::form_urlencoded::parse(receipt["body"].as_str().unwrap().as_bytes())
            .into_owned()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(form["grant_type"], "client_credentials");
        assert_eq!(form["scope"], "inventory:read");
        assert_eq!(form["client_id"], "swagger-client");
        assert_eq!(form["client_secret"], "swagger-secret");
    }
    for receipt in receipts.iter().filter(|r| r["target"] == "/health") {
        assert_eq!(receipt["authorization"], "Bearer swagger-native-token");
    }
    let before = received.lock().len();
    for flow in ["implicit", "password", "accessCode", "unknown"] {
        let record = rt.save(None, document(&origin, &token_url, flow)).unwrap();
        assert_eq!(
            record.authentication["operations"][0]["alternatives"][0]["supported"],
            false
        );
        assert!(rt
            .configure(&record.id, config.clone(), credentials.clone())
            .is_err());
    }
    assert_eq!(received.lock().len(), before);
    server.abort();
}
