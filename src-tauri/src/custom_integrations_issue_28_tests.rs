use super::*;
use crate::vault::InMemoryKeyringStore;
use std::collections::BTreeMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Debug)]
struct Receipt {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: String,
}

async fn service() -> (
    String,
    Arc<Mutex<Vec<Receipt>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let receipts = Arc::new(Mutex::new(Vec::new()));
    let captured = receipts.clone();
    let task = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0; 4096];
            let end = loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break None;
                }
                bytes.extend_from_slice(&chunk[..n]);
                assert!(bytes.len() < 512 * 1024);
                if let Some(end) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                    break Some(end + 4);
                }
            };
            let Some(end) = end else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes[..end]);
            let first: Vec<_> = text.lines().next().unwrap().split_whitespace().collect();
            let headers = text
                .lines()
                .skip(1)
                .filter_map(|line| line.split_once(':'))
                .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
                .collect::<BTreeMap<_, _>>();
            let length: usize = headers
                .get("content-length")
                .map(|v| v.parse().unwrap())
                .unwrap_or(0);
            let method = first[0].to_owned();
            let target = first[1].to_owned();
            while bytes.len() < end + length {
                let n = socket.read(&mut chunk).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&chunk[..n]);
            }
            captured.lock().push(Receipt {
                method,
                target,
                headers,
                body: String::from_utf8(bytes[end..end + length].to_vec()).unwrap(),
            });
            let body = br#"{"ok":true}"#;
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).await.unwrap();
            socket.write_all(body).await.unwrap();
        }
    });
    (origin, receipts, task)
}

fn setup() -> (Runtime, Arc<VaultState>, String) {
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
            "Auth fixture",
            None,
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    vault
        .store
        .unlock_envelope(
            &db.lock(),
            &vault.lock,
            "Auth fixture",
            Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    (Runtime::new(db, vault.clone()).unwrap(), vault, envelope.id)
}

fn document(origin: &str, scheme: Value) -> Value {
    let mut draft = import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Auth fixture","version":"1"},
        "servers":[{"url":origin}],"components":{"securitySchemes":{"auth":scheme}},"security":[{"auth":[]}],
        "paths":{"/health":{"get":{"operationId":"health","responses":{"200":{"description":"ok"}}}}}}).to_string()).unwrap();
    draft["operations"][0]["read_only"] = json!(true);
    draft["test_operation"] = json!("health");
    draft
}

#[tokio::test]
async fn public_lifecycle_sends_header_and_query_keys_and_bearer_without_basic_fallback() {
    let (origin, received, server) = service().await;
    let (runtime, _vault, envelope) = setup();
    for (scheme, credential, expected_header, query) in [
        (
            json!({"type":"apiKey","in":"header","name":"X-Special-Auth"}),
            json!({"api_key":"synthetic-key"}),
            Some(("x-special-auth", "synthetic-key")),
            false,
        ),
        (
            json!({"type":"apiKey","in":"query","name":"access_key"}),
            json!({"api_key":"synthetic&key=value"}),
            None,
            true,
        ),
        (
            json!({"type":"http","scheme":"bearer"}),
            json!({"token":"synthetic-bearer"}),
            Some(("authorization", "Bearer synthetic-bearer")),
            false,
        ),
    ] {
        let record = runtime.save(None, document(&origin, scheme)).unwrap();
        runtime
            .configure(
                &record.id,
                json!({"vault_envelope_id":envelope,"reviewed_reads":["health"]}),
                json!({"schemes":{"auth":credential}}),
            )
            .unwrap();
        runtime.test_connection(&record.id).await.unwrap();
        runtime.activate(&record.id).unwrap();
        let binding = runtime.bind(&record.id).unwrap();
        assert_eq!(
            runtime.read(&binding, "health", json!({})).await.unwrap(),
            json!({"ok":true})
        );
        let last = received.lock().last().unwrap().clone();
        assert_eq!(last.method, "GET");
        assert!(last.body.is_empty());
        if let Some((name, value)) = expected_header {
            assert_eq!(last.headers[name], value);
        }
        if query {
            let url = url::Url::parse(&format!("{origin}{}", last.target)).unwrap();
            assert_eq!(
                url.query_pairs().collect::<Vec<_>>(),
                vec![("access_key".into(), "synthetic&key=value".into())]
            );
        } else {
            assert!(!last.target.contains('?'));
        }
        if expected_header.is_none_or(|(name, _)| name != "authorization") {
            assert!(!last.headers.contains_key("authorization"));
        }
        let public = serde_json::to_string(&runtime.list().unwrap()).unwrap();
        let descriptor = runtime.descriptor(&binding).unwrap().to_string();
        for secret in ["synthetic-key", "synthetic&key=value", "synthetic-bearer"] {
            assert!(!public.contains(secret) && !descriptor.contains(secret));
        }
    }
    assert_eq!(received.lock().len(), 6);
    server.abort();
}
