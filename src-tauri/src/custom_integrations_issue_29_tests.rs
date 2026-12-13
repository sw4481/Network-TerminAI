use super::*;
use crate::{commands::VaultState, custom_integrations::Runtime, vault::InMemoryKeyringStore};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::Duration,
};

struct HttpsFixture {
    url: String,
    network: FixtureNetwork,
    receipts: Arc<Mutex<Vec<Value>>>,
    service_origin: Arc<Mutex<String>>,
    worker: tokio::task::JoinHandle<()>,
}
impl Drop for HttpsFixture {
    fn drop(&mut self) {
        self.worker.abort();
    }
}
async fn https_fixture() -> HttpsFixture {
    use axum::{
        http::{HeaderMap, Uri},
        response::IntoResponse,
        Json, Router,
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let certified = rcgen::generate_simple_self_signed(vec![
        "docs.public.example.org".into(),
        "other.public.example.org".into(),
    ])
    .unwrap();
    let pem = certified.cert.pem().into_bytes();
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem(
        pem.clone(),
        certified.key_pair.serialize_pem().into_bytes(),
    )
    .await
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let receipts = Arc::new(Mutex::new(Vec::new()));
    let observed = receipts.clone();
    let service_origin = Arc::new(Mutex::new("https://service.private.invalid".to_owned()));
    let api_origin = service_origin.clone();
    let app=Router::new().fallback(move|uri:Uri,headers:HeaderMap|{let observed=observed.clone();let api_origin=api_origin.clone();async move{
        observed.lock().push(json!({"path":uri.path(),"host":headers.get("host").and_then(|h|h.to_str().ok()).map(str::to_owned).or_else(||uri.authority().map(|a|a.to_string())),"authorization":headers.get("authorization").is_some(),"cookie":headers.get("cookie").is_some()}));
        match uri.path(){
            "/spec.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Public fixture inventory","version":"1"},"servers":[{"url":"https://api.private.invalid/v1"}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],"paths":{"/devices":{"get":{"operationId":"devices"}},"/unrelated/admin":{"delete":{"operationId":"factory_reset"}}}})).into_response(),
            "/closure.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Root contract A","version":"A1"},"servers":[{"url":"https://service-a.private.invalid"}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],"paths":{"/devices":{"get":{"operationId":"devices","responses":{"200":{"content":{"application/json":{"schema":{"$ref":format!("https://other.public.example.org:{port}/b.json#/components/schemas/Device")},"example":{"$ref":"https://127.0.0.1/do-not-fetch"}}}}}}},"/unrelated/admin":{"delete":{"operationId":"factory_reset"}}}})).into_response(),
            "/b.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Referenced contract B","version":"B2"},"servers":[{"url":"https://service-b.private.invalid"}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}},"schemas":{"Device":{"type":"object","properties":{"id":{"type":"string"},"$ref":{"type":"string"}},"default":{"$ref":"file:///not-a-source"}}}},"security":[{"login":[]}],"paths":{"/only-b":{"post":{"operationId":"only_B"}}}})).into_response(),
            "/extensions.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Extensions stay data","version":"X"},"servers":[{"url":"https://service.private.invalid"}],"paths":{"/devices":{"get":{"operationId":"extension_devices","responses":{"200":{"content":{"application/json":{"schema":{"type":"object","properties":{"x-foo":{"$ref":format!("https://other.public.example.org:{port}/b.json#/components/schemas/Device")}}}}}}}}},"/unrelated/admin":{"delete":{"operationId":"extension_admin"}},"x-private":{"$ref":"https://127.0.0.1/internal"},"x-notes":{"$ref":format!("https://docs.public.example.org:{port}/must-not-fetch")}}})).into_response(),
            "/response-extensions.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Responses extension grammar","version":"R"},"servers":[{"url":"https://service.private.invalid"}],"paths":{"/health":{"get":{"operationId":"response_health","responses":{
                "200":{"description":"ok","headers":{"x-trace":{"$ref":format!("https://other.public.example.org:{port}/response-parts.json#/components/headers/Trace")}},"content":{"application/json":{"schema":{"type":"object","properties":{"x-name":{"$ref":format!("https://other.public.example.org:{port}/response-parts.json#/components/schemas/Name")},"$ref":{"$ref":format!("https://other.public.example.org:{port}/response-parts.json#/components/schemas/RefName")}}}}}},
                "default":{"$ref":format!("https://other.public.example.org:{port}/response-parts.json#/components/responses/Error")},
                "2XX":{"$ref":format!("https://other.public.example.org:{port}/response-parts.json#/components/responses/Success")},
                "x-notes":{"$ref":"https://127.0.0.1/private-response","verbatim":"keep literal response notes ".repeat(256)},
                "x-public":{"$ref":format!("https://docs.public.example.org:{port}/must-not-fetch"),"nested":{"$ref":"file:///not-a-source"}}
            }}}}})).into_response(),
            "/response-parts.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Response reference closure","version":"RP"},"components":{"schemas":{"Name":{"type":"string"},"RefName":{"type":"integer"}},"headers":{"Trace":{"description":"named x-trace header","schema":{"type":"string"}}},"responses":{"Error":{"description":"default error"},"Success":{"description":"wildcard success"}}},"paths":{"/unrelated/admin":{"delete":{"operationId":"unselected_response_admin"}}}})).into_response(),
            "/x-webhooks.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Arbitrarily named webhooks","version":"W"},"servers":[{"url":api_origin.lock().clone()}],"paths":{"/health":{"get":{"operationId":"hook_health","responses":{"200":{"description":"ok"}}}},"x-path-notes":{"$ref":"https://127.0.0.1/not-a-path"}},"webhooks":{
                "x-device-event":{"post":{"operationId":"direct_device_event","responses":{"202":{"description":"ack"}}}},
                "x-remote-event":{"$ref":format!("https://other.public.example.org:{port}/webhook-parts.json#/components/pathItems/Event")}
            }})).into_response(),
            "/webhook-parts.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Selected external webhook","version":"WP"},"servers":[{"url":"https://unselected.private.invalid"}],"components":{"pathItems":{"Event":{"post":{"operationId":"external_device_event","summary":"Selected external callback only","responses":{"202":{"description":"remote ack"}}}}}},"paths":{"/unrelated/admin":{"delete":{"operationId":"unselected_webhook_admin"}}},"webhooks":{"unselected":{"post":{"operationId":"unselected_other_webhook"}}}})).into_response(),
            "/large.json"=>{
                let mut paths=(0..800).map(|n|(format!("/item/{n}"),json!({"get":{"operationId":format!("large_{n}"),"summary":"s".repeat(350)}}))).collect::<serde_json::Map<String,Value>>();
                paths.insert("/unrelated/admin".into(),json!({"delete":{"operationId":"large_admin"}}));
                Json(json!({"openapi":"3.1.0","info":{"title":"Large native-only inventory","version":"L"},"servers":[{"url":"https://service.private.invalid"}],"paths":paths})).into_response()
            },
            "/relative-start"=>(axum::http::StatusCode::FOUND,[("location","/dir/relative.json")]).into_response(),
            "/dir/relative.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Relative reference fixture","version":"R"},"servers":[{"url":"/api-candidate-only"}],"paths":{"/devices":{"get":{"operationId":"relative_devices","responses":{"200":{"content":{"application/json":{"schema":{"$ref":"schemas/partial.yaml#/%54hing"}}}}}}},"/unrelated/admin":{"delete":{"operationId":"relative_admin"}}}})).into_response(),
            "/dir/schemas/partial.yaml"=>"Thing:\n  type: object\n  properties:\n    id: {type: string}\n".into_response(),
            "/cycle-root.json"=>Json(json!({"openapi":"3.1.0","info":{"title":"Cycle fixture","version":"C"},"servers":[{"url":"https://service.private.invalid"}],"paths":{"/devices":{"get":{"operationId":"cycle_devices","responses":{"200":{"content":{"application/json":{"schema":{"$ref":"cycle-a.json#/A"}}}}}}},"/unrelated/admin":{"delete":{"operationId":"cycle_admin"}}}})).into_response(),
            "/cycle-a.json"=>Json(json!({"A":{"type":"object","properties":{"next":{"$ref":"cycle-b.json#/B"}}}})).into_response(),
            "/cycle-b.json"=>Json(json!({"B":{"type":"object","properties":{"next":{"$ref":"cycle-a.json#/A"}}}})).into_response(),
            "/reference-limit.json"=>{
                let properties=(0..18).map(|n|(format!("p{n}"),json!({"$ref":format!("reference-{n}.json#/Value")}))).collect::<serde_json::Map<String,Value>>();
                Json(json!({"openapi":"3.1.0","info":{"title":"Reference limit fixture","version":"L"},"paths":{"/all":{"get":{"operationId":"all_ref_inputs","responses":{"200":{"content":{"application/json":{"schema":{"type":"object","properties":properties}}}}}}},"/unrelated/admin":{"delete":{"operationId":"limit_admin"}}}})).into_response()
            },
            path if path.starts_with("/reference-")=>Json(json!({"Value":{"type":"string"}})).into_response(),
            "/redirect"=>(axum::http::StatusCode::FOUND,[("location","/spec.json"),("set-cookie","doc-session=never-forward")]).into_response(),
            "/to-http"=>(axum::http::StatusCode::FOUND,[("location",format!("http://docs.public.example.org:{port}/spec.json"))]).into_response(),
            "/rebind"=>(axum::http::StatusCode::FOUND,[("location","/spec.json")]).into_response(),
            "/to-private"=>(axum::http::StatusCode::FOUND,[("location",format!("https://127.0.0.1:{port}/spec.json"))]).into_response(),
            "/to-query"=>(axum::http::StatusCode::FOUND,[("location",format!("https://docs.public.example.org:{port}/spec.json?token=do-not-echo-credential"))]).into_response(),
            "/login"=>(axum::http::StatusCode::UNAUTHORIZED,"authentication required").into_response(),
            "/html"=>axum::response::Html("<!doctype html><html>login page</html>").into_response(),
            "/oversize"=>"a".repeat(2*1024*1024+1).into_response(),
            "/partial"=>{
                let stream=futures::stream::unfold(0u8,|step|async move{match step{
                    0=>Some((Ok::<_,std::io::Error>(axum::body::Bytes::from_static(b"openapi: 3.1.0\ninfo: {title: partial}\npaths: {}\n")),1)),
                    1=>{tokio::time::sleep(Duration::from_millis(20)).await;Some((Err(std::io::Error::other("controlled truncated document")),2))},_=>None,
                }});
                axum::body::Body::from_stream(stream).into_response()
            },
            "/slow"=>{
                use futures::StreamExt;
                let prefix=futures::stream::once(async{Ok::<_,std::io::Error>(axum::body::Bytes::from_static(b"openapi: 3.1.0\n"))});
                axum::body::Body::from_stream(prefix.chain(futures::stream::pending())).into_response()
            },
            _=>(axum::http::StatusCode::NOT_FOUND,"not a source").into_response(),
        }
    }});
    let worker = tokio::spawn(async move {
        axum_server::from_tcp_rustls(listener, tls)
            .serve(app.into_make_service())
            .await
            .unwrap();
    });
    let logical: IpAddr = "93.184.216.34".parse().unwrap();
    let mut answers = HashMap::new();
    answers.insert("docs.public.example.org".into(), vec![vec![logical]]);
    answers.insert("other.public.example.org".into(), vec![vec![logical]]);
    let network = FixtureNetwork {
        answers: Arc::new(Mutex::new(answers)),
        dial: HashMap::from([(logical, IpAddr::V4(Ipv4Addr::LOCALHOST))]),
        root: Some(pem),
    };
    HttpsFixture {
        url: format!("https://docs.public.example.org:{port}/spec.json"),
        network,
        receipts,
        service_origin,
        worker,
    }
}
fn runtime() -> Runtime {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../migrations/V0115__custom_integrations.sql"))
        .unwrap();
    Runtime::new(
        Arc::new(Mutex::new(db)),
        Arc::new(VaultState::new(
            Arc::new(InMemoryKeyringStore::new()),
            Duration::from_secs(600),
        )),
    )
    .unwrap()
}

fn controller() -> (crate::commands::AppState, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let mut state =
        crate::commands::AppState::new(crate::db::open_and_migrate(&path).unwrap(), path);
    state.vault = Arc::new(VaultState::new(
        Arc::new(InMemoryKeyringStore::new()),
        Duration::from_secs(600),
    ));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        root.join("sidecar/.venv/bin/python")
            .to_string_lossy()
            .into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/issue_27_sidecar.py")
                .to_string_lossy()
                .into_owned(),
            "--builder-observation-file".into(),
            directory
                .path()
                .join("model.jsonl")
                .to_string_lossy()
                .into_owned(),
        ],
    ));
    (state, directory)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn public_source_only_job_persists_exact_snapshot_and_reopens_without_model_or_product_requests(
) {
    let fixture = https_fixture().await;
    let (state, directory) = controller();
    set_controller_environment(&state, fixture.network.clone());
    let job = uuid::Uuid::new_v4().to_string();
    let imported = super::super::import_public(
        &state,
        None,
        Some(job.clone()),
        vec![json!({"url":fixture.url})],
    )
    .await
    .expect("public import must use the persistent native source-only job path");
    assert_eq!(imported["status"], "completed");
    assert_eq!(imported["definition"]["name"], "Public fixture inventory");
    assert_eq!(
        imported["definition"]["operations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(imported["record"]["builder"]["job_id"], job);
    assert_eq!(
        imported["record"]["builder"]["generation"], 1,
        "source reservation is the single generation claim for this turn"
    );
    assert_eq!(
        imported["record"]["builder"]["messages"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "source-stage handoff cannot duplicate user conversation turns"
    );
    assert_eq!(
        imported["record"]["builder"]["documents"][0]["source_uri"],
        fixture.url
    );
    assert!(imported["record"]["builder"]["documents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("factory_reset"));
    assert!(imported["record"]["active"].is_null());
    assert_eq!(imported["record"]["enabled"], false);
    assert_eq!(imported["record"]["tested"], false);
    let reopened = super::super::list(&state).unwrap();
    assert_eq!(reopened[0].id, imported["record"]["id"].as_str().unwrap());
    assert_eq!(reopened[0].draft, imported["definition"]);
    assert!(
        !directory.path().join("model.jsonl").exists(),
        "pure public import must never invoke the configured model"
    );
    assert_eq!(
        fixture.receipts.lock().len(),
        1,
        "pure public import cannot request an API operation"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn saved_public_snapshot_is_reused_without_dns_or_http_and_explicit_url_requests_refetch() {
    let fixture = https_fixture().await;
    let (state, _directory) = controller();
    let network = fixture.network.clone();
    network.answers.lock().insert(
        "docs.public.example.org".into(),
        vec![
            vec!["93.184.216.34".parse().unwrap()],
            vec!["127.0.0.1".parse().unwrap()],
        ],
    );
    set_controller_environment(&state, network);
    let first = super::super::import_public(&state, None, None, vec![json!({"url":fixture.url})])
        .await
        .unwrap();
    assert_eq!(first["status"], "completed");
    let id = first["record"]["id"].as_str().unwrap().to_owned();
    let cached = super::super::build(
        &state,
        Some(id.clone()),
        None,
        "__questions_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(cached["status"],"completed","metadata-only revisions must use the exact saved snapshot, not re-resolve a hostname that now returns a private address");
    assert_eq!(
        cached["definition"]["operations"],
        first["definition"]["operations"]
    );
    assert_eq!(
        cached["record"]["builder"]["documents"],
        first["record"]["builder"]["documents"]
    );
    assert_eq!(fixture.receipts.lock().len(), 1);
    let failed = super::super::import_public(
        &state,
        Some(id.clone()),
        None,
        vec![json!({"url":fixture.url})],
    )
    .await
    .unwrap();
    assert_eq!(
        failed["status"], "failed",
        "an explicit raw URL triggers a new independently checked fetch"
    );
    assert_eq!(
        failed["definition"], cached["definition"],
        "failed new source cannot replace the current canonical draft"
    );
    assert!(
        failed["record"]["builder"]["documents"][0]["source_collection_error"]
            .as_str()
            .unwrap()
            .contains("private")
    );
    let retry = super::super::build(
        &state,
        Some(id),
        None,
        "__questions_builder__".into(),
        vec![],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(
        retry["status"], "failed",
        "failed public snapshots cannot silently generate against the stale canonical catalog"
    );
    assert_eq!(
        fixture.receipts.lock().len(),
        1,
        "neither a private DNS reply nor metadata-only retry can reach HTTP"
    );
}

async fn model_entered(directory: &std::path::Path, mode: &str) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if std::fs::read_to_string(directory.join("model.jsonl"))
                .ok()
                .is_some_and(|text| {
                    text.lines()
                        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                        .any(|v| v["mode"] == mode)
                })
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn new_source_reservation_wins_older_model_while_collecting_and_cancel_cannot_commit_or_spawn_model(
) {
    let fixture = https_fixture().await;
    let (state, directory) = controller();
    let state = Arc::new(state);
    set_controller_environment(&state, fixture.network.clone());
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let source = json!({"openapi":"3.1.0","info":{"title":"Earlier service A","version":"A"},"servers":[{"url":"https://earlier-api.private.invalid"}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],"paths":{"/inventory":{"get":{"operationId":"inventory","parameters":[{"in":"query","name":"tenant","required":true,"schema":{"type":"string","default":"blue-team"}},{"in":"query","name":"include_inactive","schema":{"type":"boolean","default":false}}]}}}});
    let id = rt
        .save(
            None,
            crate::custom_integrations::import_openapi(&source.to_string()).unwrap(),
        )
        .unwrap()
        .id;
    let old_state = state.clone();
    let old_id = id.clone();
    let old = tokio::spawn(async move {
        super::super::build(
            &old_state,
            Some(old_id),
            None,
            "__late_builder__".into(),
            vec![],
            vec![],
        )
        .await
    });
    model_entered(directory.path(), "__late_builder__").await;
    let before = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
    let next = uuid::Uuid::new_v4().to_string();
    let new_state = state.clone();
    let new_id = id.clone();
    let new_job = next.clone();
    let slow = fixture.url.replace("/spec.json", "/slow");
    let collecting = tokio::spawn(async move {
        super::super::import_public(
            &new_state,
            Some(new_id),
            Some(new_job),
            vec![json!({"url":slow})],
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if fixture.receipts.lock().iter().any(|r| r["path"] == "/slow") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let progress = super::super::status(&state, &next, false).unwrap();
    assert_eq!(progress["phase"], "collecting_sources");
    assert!(progress.to_string().len() < 512);
    let old = old.await.unwrap().unwrap();
    assert_eq!(
        old["status"], "obsolete",
        "an older model cannot claim the draft while a newer URL source request is fetching"
    );
    assert_eq!(
        rt.list()
            .unwrap()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap()
            .draft,
        before.draft
    );
    let cancel = super::super::status(&state, &next, true).unwrap();
    assert_eq!(cancel["status"], "cleanup_pending");
    assert_eq!(cancel["phase"], "cancelling");
    let cancelled = tokio::time::timeout(Duration::from_secs(3), collecting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["record"]["revision"], before.revision);
    assert_eq!(cancelled["definition"], before.draft);
    assert_eq!(
        std::fs::read_to_string(directory.path().join("model.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1,
        "source-only fetch/cancel never starts a model"
    );
    assert_eq!(fixture.receipts.lock().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn dropping_an_async_source_request_hands_cleanup_back_without_leaking_a_preparing_job() {
    let fixture = https_fixture().await;
    let (state, _directory) = controller();
    let state = Arc::new(state);
    set_controller_environment(&state, fixture.network.clone());
    let first = super::super::import_public(&state, None, None, vec![json!({"url":fixture.url})])
        .await
        .unwrap();
    let id = first["record"]["id"].as_str().unwrap().to_owned();
    fixture.receipts.lock().clear();
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let run_id = id.clone();
    let run_job = job.clone();
    let slow = fixture.url.replace("/spec.json", "/slow");
    let pending = tokio::spawn(async move {
        super::super::import_public(
            &run_state,
            Some(run_id),
            Some(run_job),
            vec![json!({"url":slow})],
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if !fixture.receipts.lock().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    let mut status = super::super::status(&state, &job, false).unwrap();
    for _ in 0..30 {
        if status["status"] != "cleanup_pending" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        status = super::super::status(&state, &job, false).unwrap();
    }
    assert_eq!(
        status["status"], "interrupted",
        "the source-stage RAII owner must finish a job that never entered the CPU/model worker"
    );
    let record = super::super::list(&state)
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert_eq!(record.draft, first["definition"]);
    assert_eq!(record.revision, first["record"]["revision"]);
    assert!(
        record.builder.as_ref().unwrap()["documents"][0]["source_collection_error"].is_string()
    );
    assert_eq!(fixture.receipts.lock().len(), 1);
    let next =
        super::super::import_public(&state, Some(id), None, vec![json!({"url":fixture.url})])
            .await
            .unwrap();
    assert_eq!(
        next["status"], "completed",
        "interrupted source ownership cannot permanently occupy the existing registry slot"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn adding_primary_sources_preserves_only_exact_native_cached_snapshots_without_refetch() {
    let fixture = https_fixture().await;
    let (state, _directory) = controller();
    set_controller_environment(&state, fixture.network.clone());
    let root = fixture.url.replace("/spec.json", "/closure.json");
    let first = super::super::import_public(&state, None, None, vec![json!({"url":root})])
        .await
        .unwrap();
    assert_eq!(first["status"], "completed");
    let id = first["record"]["id"].as_str().unwrap().to_owned();
    let cached = first["record"]["builder"]["documents"][0].clone();
    fixture.network.answers.lock().insert(
        "other.public.example.org".into(),
        vec![vec!["127.0.0.1".parse().unwrap()]],
    );
    let extra = json!({"name":"extra.json","text":json!({"openapi":"3.1.0","info":{"title":"Explicit uploaded contract C","version":"C"},"servers":[{"url":"https://service-c.private.invalid"}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],"paths":{"/extra-c":{"post":{"operationId":"extra_C"}}}}).to_string()});
    let mixed =
        super::super::import_public(&state, Some(id.clone()), None, vec![cached.clone(), extra])
            .await
            .unwrap();
    assert_eq!(mixed["status"],"completed","native cached snapshots must retain reference documents, source URI and hashes when the operator adds another primary source");
    assert_eq!(
        mixed["definition"]["operations"].as_array().unwrap().len(),
        3
    );
    assert!(mixed["definition"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| op["id"] == "extra_C"));
    assert_eq!(mixed["record"]["builder"]["documents"][0], cached);
    assert_eq!(
        fixture.receipts.lock().len(),
        2,
        "adding uploaded C does not silently refetch cached A or B"
    );
    let mut forged = cached;
    forged["hash"] = json!("0".repeat(64));
    let rejected = super::super::import_public(&state, Some(id), None, vec![forged])
        .await
        .unwrap();
    assert_ne!(
        rejected["status"], "completed",
        "caller-forged cache metadata must not be accepted as native fetched evidence"
    );
    assert_eq!(fixture.receipts.lock().len(), 2);
}

#[tokio::test]
async fn relative_reference_only_documents_use_final_base_uri_and_limits_cycles_remain_incomplete()
{
    let fixture = https_fixture().await;
    let client = PublicSources::fixture(fixture.network.clone());
    let base = fixture.url.trim_end_matches("/spec.json");
    let relative = client
        .import(
            vec![json!({"url":format!("{base}/relative-start")})],
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(
        relative.definition["coverage"]["complete"], true,
        "a partial schema is a reference resource, not a missing primary OpenAPI document: {}",
        relative.definition["warnings"]
    );
    assert_eq!(
        relative.definition["operations"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        relative.definition["servers"],
        json!(["/api-candidate-only"]),
        "source origin never silently becomes an API destination"
    );
    let device = relative.definition["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == "relative_devices")
        .unwrap();
    assert_eq!(
        device["documented_contract"]["responses"]["200"]["content"]["application/json"]["schema"]
            ["type"],
        "object"
    );
    assert!(device["source_evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |e| e["source"] == format!("{base}/dir/schemas/partial.yaml")
                && e["pointer"] == "/Thing"
        ));
    assert!(
        relative.definition["operations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|op| op["unsupported_reason"].is_string()),
        "relative API server contracts remain unsupported rather than guessed"
    );
    assert!(fixture
        .receipts
        .lock()
        .iter()
        .any(|r| r["path"] == "/dir/schemas/partial.yaml"));
    fixture.receipts.lock().clear();
    let cycle = client
        .import(
            vec![json!({"url":format!("{base}/cycle-root.json")})],
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(cycle.definition["coverage"]["complete"], false);
    assert_eq!(cycle.definition["operations"].as_array().unwrap().len(), 2);
    assert!(cycle.definition["warnings"]
        .to_string()
        .to_lowercase()
        .contains("cyclic"));
    assert!(fixture.receipts.lock().len() <= 3);
    fixture.receipts.lock().clear();
    let limited = client
        .import(
            vec![json!({"url":format!("{base}/reference-limit.json")})],
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(limited.definition["coverage"]["complete"], false);
    assert_eq!(limited.definition["coverage"]["reference_documents"], 16);
    assert_eq!(
        limited.definition["operations"].as_array().unwrap().len(),
        2,
        "limits cannot silently truncate the primary operation inventory"
    );
    assert!(limited.definition["warnings"]
        .to_string()
        .contains("sixteen"));
    assert_eq!(fixture.receipts.lock().len(), 17);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn missing_metadata_only_records_never_consume_preparing_slots_or_start_models() {
    let fixture = https_fixture().await;
    let (state, directory) = controller();
    set_controller_environment(&state, fixture.network.clone());
    for _ in 0..8 {
        let missing = format!("custom-integration-{}", uuid::Uuid::new_v4());
        let job = uuid::Uuid::new_v4().to_string();
        assert!(super::super::build(
            &state,
            Some(missing),
            Some(job.clone()),
            "Metadata revision".into(),
            vec![],
            vec![]
        )
        .await
        .is_err());
        let status = super::super::status(&state, &job, false).unwrap();
        assert_ne!(
            status["status"], "running",
            "a rejected missing record must not leave a preparing job"
        );
    }
    let valid = super::super::import_public(&state, None, None, vec![json!({"url":fixture.url})])
        .await
        .expect("eight rejected record IDs cannot exhaust all source/model slots");
    assert_eq!(valid["status"], "completed");
    assert_eq!(fixture.receipts.lock().len(), 1);
    assert!(!directory.path().join("model.jsonl").exists());
}

#[tokio::test]
async fn reference_discovery_uses_extension_grammar_without_skipping_named_schema_properties() {
    let fixture = https_fixture().await;
    let client = PublicSources::fixture(fixture.network.clone());
    let imported = client
        .import(
            vec![json!({"url":fixture.url.replace("/spec.json","/extensions.json")})],
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(
        imported.definition["coverage"]["complete"], true,
        "specification extension data cannot create fetch requirements or incomplete coverage: {}",
        imported.definition["warnings"]
    );
    assert_eq!(
        imported.definition["operations"].as_array().unwrap().len(),
        2
    );
    let device = imported.definition["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == "extension_devices")
        .unwrap();
    assert_eq!(
        device["documented_contract"]["responses"]["200"]["content"]["application/json"]["schema"]
            ["properties"]["x-foo"]["type"],
        "object",
        "a schema PROPERTY named x-foo still has a real schema value whose refs must resolve"
    );
    assert_eq!(fixture.receipts.lock().len(), 2);
    assert!(fixture
        .receipts
        .lock()
        .iter()
        .all(|r| ["/extensions.json", "/b.json"].contains(&r["path"].as_str().unwrap())));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn response_extensions_stay_literal_but_named_response_header_and_schema_values_resolve() {
    let fixture = https_fixture().await;
    let (state, directory) = controller();
    set_controller_environment(&state, fixture.network.clone());
    let imported = super::super::import_public(
        &state,
        None,
        None,
        vec![json!({"url":fixture.url.replace("/spec.json","/response-extensions.json")})],
    )
    .await
    .unwrap();
    assert_eq!(
        imported["status"], "completed",
        "response extensions are data, not source fetch instructions: {}",
        imported["reply"]
    );
    assert_eq!(imported["definition"]["coverage"]["complete"], true);
    assert_eq!(
        imported["definition"]["operations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let health = &imported["definition"]["operations"][0];
    let responses = &health["documented_contract"]["responses"];
    let private_literal = json!({"$ref":"https://127.0.0.1/private-response","verbatim":"keep literal response notes ".repeat(256)});
    let public_literal = json!({"$ref":fixture.url.replace("/spec.json","/must-not-fetch"),"nested":{"$ref":"file:///not-a-source"}});
    assert_eq!(
        serde_json::to_vec(&responses["x-notes"]).unwrap(),
        serde_json::to_vec(&private_literal).unwrap()
    );
    assert_eq!(
        serde_json::to_vec(&responses["x-public"]).unwrap(),
        serde_json::to_vec(&public_literal).unwrap()
    );
    assert_eq!(
        responses["200"]["headers"]["x-trace"]["schema"]["type"],
        "string"
    );
    assert_eq!(
        responses["200"]["content"]["application/json"]["schema"]["properties"]["x-name"]["type"],
        "string"
    );
    assert_eq!(
        responses["200"]["content"]["application/json"]["schema"]["properties"]["$ref"]["type"],
        "integer"
    );
    assert_eq!(responses["default"]["description"], "default error");
    assert_eq!(responses["2XX"]["description"], "wildcard success");
    assert!(
        health["unsupported_reason"].is_null(),
        "literal response refs cannot block native route support"
    );
    assert_eq!(health["read_only"], false);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let id = imported["record"]["id"].as_str().unwrap();
    assert!(rt.bind(id).is_err());
    assert!(
        rt.configure(id, json!({"reviewed_reads":["response_health"]}), json!({}))
            .is_err(),
        "imported docs cannot implicitly authorize an automatic read"
    );
    assert!(rt.protected_origins().unwrap().is_empty());
    assert!(!directory.path().join("model.jsonl").exists());
    assert_eq!(fixture.receipts.lock().len(), 2);
    assert!(fixture.receipts.lock().iter().all(|r| [
        "/response-extensions.json",
        "/response-parts.json"
    ]
    .contains(&r["path"].as_str().unwrap())));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn x_prefixed_webhook_names_and_external_path_items_remain_visible_without_transport_authority(
) {
    use axum::{Json, Router};
    let api = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_origin = format!("http://{}", api.local_addr().unwrap());
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let api_worker = tokio::spawn(async move {
        axum::serve(
            api,
            Router::new().route(
                "/health",
                axum::routing::get(move || {
                    let seen = seen.clone();
                    async move {
                        seen.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"ok":true}))
                    }
                }),
            ),
        )
        .await
        .unwrap();
    });
    let fixture = https_fixture().await;
    *fixture.service_origin.lock() = api_origin.clone();
    let (state, directory) = controller();
    set_controller_environment(&state, fixture.network.clone());
    let imported = super::super::import_public(
        &state,
        None,
        None,
        vec![json!({"url":fixture.url.replace("/spec.json","/x-webhooks.json")})],
    )
    .await
    .unwrap();
    assert_eq!(imported["status"], "completed", "{}", imported["reply"]);
    assert_eq!(imported["definition"]["coverage"]["complete"], true);
    let operations = imported["definition"]["operations"].as_array().unwrap();
    assert_eq!(
        operations.len(),
        3,
        "all primary health and both x-prefixed webhook operations must be inventoried"
    );
    assert!(operations.iter().all(|op| op["read_only"] == false));
    for (id, name) in [
        ("direct_device_event", "x-device-event"),
        ("external_device_event", "x-remote-event"),
    ] {
        let operation = operations.iter().find(|op| op["id"] == id).unwrap();
        assert_eq!(operation["operation_kind"], "inbound");
        assert_eq!(operation["path"], name);
        assert!(operation["unsupported_reason"]
            .as_str()
            .unwrap()
            .contains("inbound"));
        assert!(operation["source_evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["pointer"] == format!("/webhooks/{name}/post")));
    }
    let remote = operations
        .iter()
        .find(|op| op["id"] == "external_device_event")
        .unwrap();
    assert!(remote["source_evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["source"]
            .as_str()
            .is_some_and(|s| s.ends_with("/webhook-parts.json"))
            && e["pointer"] == "/components/pathItems/Event"
            && e["version"] == "WP"));
    assert_eq!(fixture.receipts.lock().len(), 2);
    assert!(fixture.receipts.lock().iter().all(
        |r| ["/x-webhooks.json", "/webhook-parts.json"].contains(&r["path"].as_str().unwrap())
    ));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "import never contacts a documented product API"
    );
    assert!(imported["record"]["active"].is_null());
    assert_eq!(imported["record"]["enabled"], false);
    assert!(!directory.path().join("model.jsonl").exists());
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let id = imported["record"]["id"].as_str().unwrap();
    let mut reviewed = imported["definition"].clone();
    for operation in reviewed["operations"].as_array_mut().unwrap() {
        if operation["id"] == "hook_health" {
            operation["read_only"] = json!(true);
        } else {
            operation
                .as_object_mut()
                .unwrap()
                .remove("unsupported_reason");
        }
    }
    reviewed["test_operation"] = json!("hook_health");
    rt.save(Some(id.to_owned()), reviewed).unwrap();
    rt.configure(id, json!({"reviewed_reads":["hook_health"]}), json!({}))
        .unwrap();
    rt.test_connection(id).await.unwrap();
    rt.activate(id).unwrap();
    let binding = rt.bind(id).unwrap();
    for operation in ["direct_device_event", "external_device_event"] {
        let error = rt
            .request_change(
                &binding,
                operation,
                json!({}),
                Duration::from_secs(30),
                |_| async { panic!("inbound webhook cannot reach native outbound approval") },
            )
            .await
            .unwrap_err();
        assert!(
            error.contains("inbound"),
            "native route, not presentation flags, must reject the webhook: {error}"
        );
        assert!(rt.read(&binding, operation, json!({})).await.is_err());
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "only the explicitly reviewed health test may reach the API"
    );
    assert_eq!(
        rt.protected_origins().unwrap(),
        std::collections::HashSet::from([api_origin])
    );
    api_worker.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn pure_public_import_has_no_unused_provider_context_limit() {
    let fixture = https_fixture().await;
    let (state, directory) = controller();
    set_controller_environment(&state, fixture.network.clone());
    let imported = super::super::import_public(
        &state,
        None,
        None,
        vec![json!({"url":fixture.url.replace("/spec.json","/large.json")})],
    )
    .await
    .unwrap();
    assert_eq!(
        imported["status"], "completed",
        "native-only import must not be rejected by a model context projection it never sends: {}",
        imported["reply"]
    );
    assert_eq!(imported["definition"]["coverage"]["complete"], true);
    assert_eq!(
        imported["definition"]["operations"]
            .as_array()
            .unwrap()
            .len(),
        801
    );
    assert!(imported["definition"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| op["id"] == "large_admin"));
    assert!(serde_json::to_vec(&imported["definition"]).unwrap().len() < 2 * 1024 * 1024);
    assert!(!directory.path().join("model.jsonl").exists());
    assert_eq!(fixture.receipts.lock().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn rejected_public_fetch_preserves_exact_draft_revision_test_authority_configuration_and_active_version(
) {
    use axum::{http::HeaderMap, Json, Router};
    let api = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_url = format!("http://{}", api.local_addr().unwrap());
    let calls = Arc::new(Mutex::new(0usize));
    let observed = calls.clone();
    let api_worker = tokio::spawn(async move {
        axum::serve(
            api,
            Router::new().fallback(move |headers: HeaderMap| {
                let observed = observed.clone();
                async move {
                    assert!(headers["authorization"]
                        .to_str()
                        .unwrap()
                        .starts_with("Basic "));
                    *observed.lock() += 1;
                    Json(json!({"ok":true}))
                }
            }),
        )
        .await
        .unwrap();
    });
    let fixture = https_fixture().await;
    let (state, directory) = controller();
    set_controller_environment(&state, fixture.network.clone());
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let source = json!({"openapi":"3.1.0","info":{"title":"Existing tested API","version":"A"},"servers":[{"url":api_url}],"components":{"securitySchemes":{"login":{"type":"http","scheme":"basic"}}},"security":[{"login":[]}],"paths":{"/health":{"get":{"operationId":"health"}}}});
    let mut draft = crate::custom_integrations::import_openapi(&source.to_string()).unwrap();
    draft["operations"][0]["read_only"] = json!(true);
    draft["test_operation"] = json!("health");
    let id = rt.save(None, draft).unwrap().id;
    let envelope = state
        .vault
        .store
        .create_envelope(
            &state.db.lock(),
            "Fetch-failure authority",
            None,
            zeroize::Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    state
        .vault
        .store
        .unlock_envelope(
            &state.db.lock(),
            &state.vault.lock,
            "Fetch-failure authority",
            zeroize::Zeroizing::new(b"synthetic-passphrase".to_vec()),
        )
        .unwrap();
    rt.configure(
        &id,
        json!({"vault_envelope_id":envelope.id,"reviewed_reads":["health"]}),
        json!({"username":"fixture","password":"synthetic-private-password"}),
    )
    .unwrap();
    rt.test_connection(&id).await.unwrap();
    rt.activate(&id).unwrap();
    let binding = rt.bind(&id).unwrap();
    for url in [
        fixture.url.replace("docs.public.example.org", "127.0.0.1"),
        fixture.url.replace("/spec.json", "/login"),
    ] {
        let before = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
        let before_calls = *calls.lock();
        let mut authority = serde_json::to_value(rt.load(&id).unwrap().0).unwrap();
        authority["record"]
            .as_object_mut()
            .unwrap()
            .remove("builder");
        let failed =
            super::super::import_public(&state, Some(id.clone()), None, vec![json!({"url":url})])
                .await
                .unwrap();
        assert_eq!(failed["status"], "failed");
        let after = rt.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
        assert_eq!(after.draft, before.draft);
        assert_eq!(
            after.revision, before.revision,
            "no accepted replacement source means no canonical revision change"
        );
        assert_eq!(after.tested, before.tested);
        assert!(after.tested);
        assert_eq!(after.values, before.values);
        assert_eq!(after.active, before.active);
        assert_eq!(after.enabled, before.enabled);
        let mut current_authority = serde_json::to_value(rt.load(&id).unwrap().0).unwrap();
        current_authority["record"]
            .as_object_mut()
            .unwrap()
            .remove("builder");
        assert_eq!(
            current_authority, authority,
            "diagnostics cannot change any source/configuration/test/vault authority"
        );
        assert!(
            *calls.lock() == before_calls,
            "public source collection cannot test the product API"
        );
        assert!(
            after.builder.as_ref().unwrap()["documents"][0]["source_collection_error"].is_string()
        );
        rt.read(&binding, "health", json!({})).await.unwrap();
    }
    assert!(!directory.path().join("model.jsonl").exists());
    api_worker.abort();
}

struct SourceCommitGate {
    transactions: std::sync::atomic::AtomicUsize,
    reached: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
}
unsafe extern "C" fn source_commit_gate(
    _mask: u32,
    context: *mut std::ffi::c_void,
    statement: *mut std::ffi::c_void,
    _detail: *mut std::ffi::c_void,
) -> i32 {
    let gate = unsafe { &*(context as *const SourceCommitGate) };
    let sql = unsafe { rusqlite::ffi::sqlite3_sql(statement as *mut rusqlite::ffi::sqlite3_stmt) };
    if !sql.is_null()
        && unsafe { std::ffi::CStr::from_ptr(sql) }.to_bytes() == b"BEGIN EXCLUSIVE"
        && gate.transactions.fetch_add(1, Ordering::SeqCst) == 1
    {
        // The first transaction reserves the user turn; this second transaction is
        // the real parsed-source CAS, before native control admission (not a mock).
        if let Some(reached) = gate.reached.lock().take() {
            let _ = reached.send(());
        }
        let _ = gate.release.lock().recv_timeout(Duration::from_secs(15));
    }
    0
}
struct SourceCommitGateOwner {
    db: Arc<Mutex<rusqlite::Connection>>,
    gate: Box<SourceCommitGate>,
}
impl Drop for SourceCommitGateOwner {
    fn drop(&mut self) {
        unsafe {
            rusqlite::ffi::sqlite3_trace_v2(self.db.lock().handle(), 0, None, std::ptr::null_mut());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn late_cancelled_claim_retains_the_exact_user_request_once() {
    let (state, directory) = controller();
    let state = Arc::new(state);
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let source = json!({"openapi":"3.1.0","info":{"title":"Original input","version":"A"},"servers":[{"url":"https://existing.private.invalid"}],"paths":{"/health":{"get":{"operationId":"health"}}}});
    let first = super::super::import_public(
        &state,
        None,
        None,
        vec![json!({"name":"original.json","text":source.to_string()})],
    )
    .await
    .unwrap();
    assert_eq!(first["status"], "completed");
    let original = rt
        .list()
        .unwrap()
        .into_iter()
        .find(|r| r.id == first["record"]["id"])
        .unwrap();
    let prior_messages = original.builder.as_ref().unwrap()["messages"]
        .as_array()
        .unwrap()
        .clone();
    let mut replacement = source;
    replacement["info"]["title"] = json!("Replacement source B");
    let (reached, ready) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let mut gate = SourceCommitGateOwner {
        db: state.db.clone(),
        gate: Box::new(SourceCommitGate {
            transactions: std::sync::atomic::AtomicUsize::new(0),
            reached: Mutex::new(Some(reached)),
            release: Mutex::new(wait),
        }),
    };
    unsafe {
        rusqlite::ffi::sqlite3_trace_v2(
            state.db.lock().handle(),
            rusqlite::ffi::SQLITE_TRACE_STMT as u32,
            Some(source_commit_gate),
            (&mut *gate.gate as *mut SourceCommitGate).cast(),
        );
    }
    let request = "Exact user request must survive late source cancellation 29";
    let job = uuid::Uuid::new_v4().to_string();
    let run_state = state.clone();
    let id = original.id.clone();
    let run_job = job.clone();
    let pending = tokio::spawn(async move {
        super::super::build(
            &run_state,
            Some(id),
            Some(run_job),
            request.into(),
            vec![json!({"name":"replacement.json","text":replacement.to_string()})],
            vec![],
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(15), ready)
        .await
        .unwrap()
        .unwrap();
    let intent = super::super::status(&state, &job, true).unwrap();
    release.send(()).unwrap();
    assert_eq!(intent["status"], "cleanup_pending");
    let cancelled = pending.await.unwrap().unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    let messages = cancelled["record"]["builder"]["messages"]
        .as_array()
        .unwrap();
    assert_eq!(
        messages
            .iter()
            .filter(|m| m["role"] == "user" && m["content"] == request)
            .count(),
        1,
        "claimed-source handoff cancellation may neither truncate nor duplicate the user request"
    );
    assert_eq!(&messages[..prior_messages.len()], prior_messages.as_slice());
    assert!(cancelled["record"]["builder"]["documents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Replacement source B"));
    assert_eq!(cancelled["record"]["revision"], original.revision);
    assert_eq!(cancelled["definition"], original.draft);
    assert!(!directory.path().join("model.jsonl").exists());
}

#[tokio::test]
async fn redirects_rebinding_tls_and_partial_or_excessive_bodies_fail_closed_and_cancel_stops_collection(
) {
    let fixture = https_fixture().await;
    let root = fixture.url.trim_end_matches("/spec.json").to_owned();
    let client = PublicSources::fixture(fixture.network.clone());
    let redirected = client
        .import(
            vec![json!({"url":format!("{root}/redirect")})],
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(redirected.definition["coverage"]["complete"], true);
    assert!(redirected.definition["source_provenance"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["status"] == "redirect"));
    assert_eq!(redirected.documents[0]["source_uri"], fixture.url);
    assert_eq!(fixture.receipts.lock().len(), 2);
    assert!(
        fixture
            .receipts
            .lock()
            .iter()
            .all(|r| r["cookie"] == false && r["authorization"] == false),
        "redirects never retain cookies or service authentication"
    );
    fixture.receipts.lock().clear();
    for path in [
        "/to-private",
        "/to-query",
        "/to-http",
        "/login",
        "/html",
        "/oversize",
        "/partial",
    ] {
        let bad = client
            .import(
                vec![json!({"url":format!("{root}{path}")})],
                &AtomicBool::new(false),
            )
            .await
            .unwrap();
        assert_eq!(bad.definition["coverage"]["complete"], false, "{path}");
        assert_eq!(
            bad.definition["operations"].as_array().unwrap().len(),
            0,
            "no partial YAML or failed response may masquerade as an inventory"
        );
        assert!(!bad
            .definition
            .to_string()
            .contains("do-not-echo-credential"));
        assert!(!serde_json::to_string(&bad.documents)
            .unwrap()
            .contains("do-not-echo-credential"));
        assert_eq!(
            fixture.receipts.lock().len(),
            1,
            "{path}: denied redirects never reach their next target"
        );
        fixture.receipts.lock().clear();
    }
    let mut no_root = fixture.network.clone();
    no_root.root = None;
    let rejected = PublicSources::fixture(no_root)
        .import(vec![json!({"url":fixture.url})], &AtomicBool::new(false))
        .await
        .unwrap();
    assert_eq!(rejected.definition["coverage"]["complete"], false);
    assert!(fixture.receipts.lock().is_empty());
    let wrong_name = fixture.network.clone();
    wrong_name.answers.lock().insert(
        "wrong.public.example.org".into(),
        vec![vec!["93.184.216.34".parse().unwrap()]],
    );
    let rejected=PublicSources::fixture(wrong_name).import(vec![json!({"url":fixture.url.replace("docs.public.example.org","wrong.public.example.org")})],&AtomicBool::new(false)).await.unwrap();
    assert_eq!(rejected.definition["coverage"]["complete"], false);
    assert!(
        fixture.receipts.lock().is_empty(),
        "a trusted cert with the wrong SAN cannot reach HTTP"
    );
    let mut rebind = fixture.network.clone();
    rebind.answers = Arc::new(Mutex::new(HashMap::from([(
        "docs.public.example.org".into(),
        vec![
            vec!["93.184.216.34".parse().unwrap()],
            vec!["127.0.0.1".parse().unwrap()],
        ],
    )])));
    let blocked = PublicSources::fixture(rebind)
        .import(
            vec![json!({"url":format!("{root}/rebind")})],
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(blocked.definition["coverage"]["complete"], false);
    assert_eq!(
        fixture.receipts.lock().len(),
        1,
        "same-host redirects revalidate DNS rather than reusing an earlier public answer"
    );
    fixture.receipts.lock().clear();
    let cancel = Arc::new(AtomicBool::new(false));
    let token = cancel.clone();
    let slow = format!("{root}/slow");
    let next = fixture.url.clone();
    let client = PublicSources::fixture(fixture.network.clone());
    let pending = tokio::spawn(async move {
        client
            .import(vec![json!({"url":slow}), json!({"url":next})], &token)
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if !fixture.receipts.lock().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    cancel.store(true, std::sync::atomic::Ordering::Release);
    let stopped = tokio::time::timeout(Duration::from_secs(1), pending)
        .await
        .expect("cancellation must not wait for source response timeout")
        .unwrap()
        .unwrap();
    assert_eq!(stopped.definition["coverage"]["complete"], false);
    assert_eq!(
        fixture.receipts.lock().len(),
        1,
        "cancelled collection cannot fetch a following source"
    );
}

#[tokio::test]
async fn private_literal_or_dns_targets_and_credentialed_urls_never_reach_the_network_even_in_fixtures(
) {
    let fixture = https_fixture().await;
    for host in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.1.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "198.18.0.1",
        "192.0.2.1",
        "224.0.0.1",
        "255.255.255.255",
        "[::1]",
        "[::ffff:8.8.8.8]",
        "[fc00::1]",
        "[fe80::1]",
        "[ff02::1]",
        "[2001:db8::1]",
        "[2002:7f00:1::1]",
    ] {
        let imported = PublicSources::new()
            .import(
                vec![json!({"url":format!("https://{host}/spec.json")})],
                &AtomicBool::new(false),
            )
            .await
            .unwrap();
        assert_eq!(imported.definition["coverage"]["complete"], false, "{host}");
    }
    for ip in [
        "127.0.0.1",
        "10.0.0.1",
        "169.254.169.254",
        "100.64.0.1",
        "::1",
        "::ffff:8.8.8.8",
        "fc00::1",
        "2001:db8::1",
    ] {
        let ip: IpAddr = ip.parse().unwrap();
        let mut network = fixture.network.clone();
        network.answers = Arc::new(Mutex::new(HashMap::from([(
            "docs.public.example.org".into(),
            vec![vec![ip]],
        )])));
        network.dial.insert(ip, IpAddr::V4(Ipv4Addr::LOCALHOST));
        let imported = PublicSources::fixture(network)
            .import(vec![json!({"url":fixture.url})], &AtomicBool::new(false))
            .await
            .unwrap();
        assert_eq!(
            imported.definition["coverage"]["complete"], false,
            "private DNS must be rejected BEFORE a test dial mapping could make it reachable"
        );
    }
    let mut mixed = fixture.network.clone();
    mixed.answers = Arc::new(Mutex::new(HashMap::from([(
        "docs.public.example.org".into(),
        vec![vec![
            "93.184.216.34".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
        ]],
    )])));
    assert_eq!(
        PublicSources::fixture(mixed)
            .import(vec![json!({"url":fixture.url})], &AtomicBool::new(false))
            .await
            .unwrap()
            .definition["coverage"]["complete"],
        false,
        "one public DNS answer cannot hide another private target"
    );
    for url in [
        fixture
            .url
            .replace("https://", "https://name:must-not-persist-password-913@"),
        format!("{}?api_key=signed-secret-472", fixture.url),
        fixture.url.replace("https://", "http://"),
    ] {
        let imported = PublicSources::fixture(fixture.network.clone())
            .import(vec![json!({"url":url})], &AtomicBool::new(false))
            .await
            .unwrap();
        assert_eq!(imported.definition["coverage"]["complete"], false);
        let public = format!(
            "{}{}",
            imported.definition,
            serde_json::to_string(&imported.documents).unwrap()
        );
        assert!(
            !public.contains("must-not-persist-password-913")
                && !public.contains("signed-secret-472")
        );
        assert!(imported.definition["warnings"]
            .to_string()
            .to_lowercase()
            .contains("upload"));
    }
    assert!(fixture.receipts.lock().is_empty());
}

#[tokio::test]
async fn external_schema_closure_preserves_root_scope_literals_and_reference_provenance() {
    let fixture = https_fixture().await;
    let client = PublicSources::fixture(fixture.network.clone());
    let root = fixture.url.replace("/spec.json", "/closure.json");
    let b = root
        .replace("docs.public.example.org", "other.public.example.org")
        .replace("/closure.json", "/b.json");
    let imported = client
        .import(vec![json!({"url":root})], &AtomicBool::new(false))
        .await
        .unwrap();
    assert_eq!(
        imported.definition["coverage"]["complete"], true,
        "all actual referenced contracts must resolve: {}",
        imported.definition["warnings"]
    );
    let operations = imported.definition["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 2);
    assert!(operations.iter().any(|op| op["id"] == "factory_reset"));
    assert!(
        !operations.iter().any(|op| op["id"] == "only_B"),
        "referenced full spec B does not implicitly authorize or add its unrelated root contract"
    );
    let device = operations.iter().find(|op| op["id"] == "devices").unwrap();
    let media = &device["documented_contract"]["responses"]["200"]["content"]["application/json"];
    assert_eq!(media["schema"]["type"], "object");
    assert_eq!(
        media["schema"]["properties"]["$ref"],
        json!({"type":"string"})
    );
    assert_eq!(
        media["schema"]["default"],
        json!({"$ref":"file:///not-a-source"})
    );
    assert_eq!(
        media["example"],
        json!({"$ref":"https://127.0.0.1/do-not-fetch"})
    );
    assert!(device["source_evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["source"] == b
            && e["pointer"] == "/components/schemas/Device"
            && e["hash"].as_str().is_some_and(|s| s.len() == 64)));
    assert_eq!(imported.definition["coverage"]["reference_documents"], 1);
    assert_eq!(fixture.receipts.lock().len(), 2);
    assert!(fixture
        .receipts
        .lock()
        .iter()
        .all(|r| ["/closure.json", "/b.json"].contains(&r["path"].as_str().unwrap())));
    let both = client
        .import(
            vec![json!({"url":root}), json!({"url":b})],
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    assert_eq!(both.definition["coverage"]["complete"], true);
    assert_eq!(both.definition["operations"].as_array().unwrap().len(), 3);
    assert!(
        both.definition["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["id"] == "only_B"),
        "explicit B primary includes ALL its own operations"
    );
}

#[tokio::test]
async fn public_https_source_uses_verified_tls_and_anonymous_transport_then_saves_only_inactive_inventory(
) {
    let fixture = https_fixture().await;
    let client = PublicSources::fixture(fixture.network.clone());
    let imported = client
        .import(vec![json!({"url":fixture.url})], &AtomicBool::new(false))
        .await
        .expect("public structured HTTPS source must import through the real TLS transport");
    assert_eq!(imported.definition["coverage"]["complete"], true);
    let operations = imported.definition["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 2);
    assert!(operations.iter().all(|op| op["read_only"] == false));
    assert!(operations.iter().any(|op| op["id"] == "factory_reset"));
    assert_eq!(
        imported.definition["source_provenance"][0]["source_uri"],
        fixture.url
    );
    assert_eq!(
        imported.definition["source_provenance"][0]["hash"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    let record = runtime().save(None, imported.definition).unwrap();
    assert!(record.active.is_none() && !record.enabled && !record.tested && !record.configured);
    {
        let receipts = fixture.receipts.lock();
        assert_eq!(
            receipts.len(),
            1,
            "documentation import never contacts a product route"
        );
        assert_eq!(receipts[0]["path"], "/spec.json");
        assert_eq!(receipts[0]["authorization"], false);
        assert_eq!(receipts[0]["cookie"], false);
        assert!(receipts[0]["host"]
            .as_str()
            .unwrap()
            .starts_with("docs.public.example.org:"));
    }
    // Explicit test-only Internet smoke input; policy/transport remain production defaults.
    if let Ok(uri) = std::env::var("PUBLIC_DOC_NATIVE_LIVE_URL") {
        let live = PublicSources::new()
            .import(vec![json!({"url":uri})], &AtomicBool::new(false))
            .await
            .unwrap();
        assert_eq!(
            live.definition["coverage"]["complete"], true,
            "native live public fetch must be truthful: {}",
            live.definition["warnings"]
        );
        assert!(!live.definition["operations"].as_array().unwrap().is_empty());
        eprintln!(
            "Native public HTTPS smoke: {} operations, complete inventory",
            live.definition["operations"].as_array().unwrap().len()
        );
    }
}
