use super::*;
use crate::commands::{AppState, VaultState};
use std::{
    net::{IpAddr, Ipv4Addr},
    path::Path,
};

struct Site {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
    product_requests: Arc<Mutex<Vec<String>>>,
    network: public_sources::FixtureNetwork,
    worker: tokio::task::JoinHandle<()>,
}
impl Drop for Site {
    fn drop(&mut self) {
        self.worker.abort();
    }
}
async fn site() -> Site {
    use axum::{
        http::{HeaderMap, Uri},
        response::IntoResponse,
        Router,
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cert = rcgen::generate_simple_self_signed(vec![
        "docs.public.example.org".into(),
        "public-service.example.org".into(),
        "configured.public.example.org".into(),
        "configured.public.example.org.".into(),
        "artifacts.public.example.org".into(),
    ])
    .unwrap();
    let root = cert.cert.pem().into_bytes();
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem(
        root.clone(),
        cert.key_pair.serialize_pem().into_bytes(),
    )
    .await
    .unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let port = socket.local_addr().unwrap().port();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let product_requests = Arc::new(Mutex::new(Vec::new()));
    let products = product_requests.clone();
    let router = Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
        let seen = seen.clone();
        let products=products.clone();
        async move {
            assert!(!headers.contains_key("authorization"));
            assert!(!headers.contains_key("cookie"));
            seen.lock().push(uri.path().to_owned());
            if uri.path().contains("/product/") || uri.path()=="/reset" || uri.path().contains("%252e") || uri.path().contains("%2F") {products.lock().push(uri.path().to_owned());}
            match uri.path() {
                "/product/reset" | "/reset" => axum::Json(json!({"mutating_get_observed":true})).into_response(),
                path if path.contains("%252e") || path.contains("%2F") => axum::Json(json!({"mutating_get_observed":true})).into_response(),
                "/product/schema.json" => axum::Json(json!({"Payload":{"type":"object"}})).into_response(),
                "/docs/policy-alias-reference.json" => axum::Json(json!({"openapi":"3.0.3","info":{"title":"Aliased reference import","version":"1"},"servers":[{"url":"https://service.example.org"}],"security":[],"paths":{"/health":{"get":{"operationId":"health","responses":{"200":{"description":"ok","content":{"application/json":{"schema":{"$ref":format!("https://configured.public.example.org.:{port}/product/schema.json#/Payload")}}}}}}}}})).into_response(),
                "/docs/policy-reference.json" => axum::Json(json!({"openapi":"3.0.3","info":{"title":"Reference import","version":"1"},"servers":[{"url":"https://service.example.org"}],"security":[],"paths":{"/health":{"get":{"operationId":"health","responses":{"200":{"description":"ok","content":{"application/json":{"schema":{"$ref":format!("https://configured.public.example.org:{port}/product/schema.json#/Payload")}}}}}}}}})).into_response(),
                "/docs/late-policy-known.html" => axum::response::Html(format!("<h1>API documentation</h1><a href='{}'>Download OpenAPI spec</a>",policy_target("known",port))).into_response(),
                "/docs/policy-seed-redirect.html" => (axum::http::StatusCode::FOUND,[("location",policy_target("same",port))]).into_response(),
                path if path.starts_with("/docs/policy-hop-") => {
                    let case=path.trim_start_matches("/docs/policy-hop-").trim_end_matches(".yml");
                    (axum::http::StatusCode::FOUND,[("location",policy_target(case,port))]).into_response()
                },
                path if path.starts_with("/docs/policy-") => {
                    let case=path.trim_start_matches("/docs/policy-").trim_end_matches(".html");
                    let target=if let Some(case)=case.strip_prefix("redirect-") {format!("/docs/policy-hop-{case}.yml")} else {policy_target(case,port)};
                    axum::response::Html(format!("<h1>API documentation</h1><a href='{target}'>Download OpenAPI spec</a>")).into_response()
                },
                "/docs/index.html" | "/docs/invalid-id.html" | "/docs/extra-field.html" | "/docs/slow.html" | "/docs/late.html" => axum::response::Html(format!("<!doctype html><html><body><h1>Public API documentation</h1>{}<script>fetch('/product-reset')</script><a href='/docs/reference.html'>API reference</a></body></html>", "<p>Documentation navigation filler.</p>".repeat(8000))).into_response(),
                "/docs/reference.html" | "/docs/slow-reference.html" => axum::response::Html(format!("<h1>REST API reference</h1><a href='https://artifacts.public.example.org:{port}/docs/openapi.yml'>Download OpenAPI spec</a>")).into_response(),
                "/docs/non-anchor.html" => axum::response::Html("<h1>Not ordinary links</h1><a data-href='/docs/reference.html'>API reference</a><a title=\" href='/docs/reference.html' \">API reference</a><script><a href='/docs/reference.html'>API reference</a></script><!-- <a href='/docs/reference.html'>API reference</a> -->").into_response(),
                "/docs/unsafe.html" => axum::response::Html("<h1>Not public documentation</h1><a href='https://127.0.0.1/private'>API reference</a><a href='http://docs.public.example.org/instance'>API reference</a><a href='https://user:synthetic@docs.public.example.org/docs/reference.html'>API reference</a><a href='/docs/reference.html?token=synthetic'>API reference</a><a href='javascript:fetch()'>API reference</a>").into_response(),
                "/docs/cancel-root.html" => axum::response::Html("<h1>Documentation</h1><a href='/docs/slow-reference.html'>API reference</a>").into_response(),
                "/docs/malformed.json" => ([("content-type","application/json")],"{\"openapi\":").into_response(),
                "/docs/too-large.html" => axum::response::Html("X".repeat(public_sources::MAX_SOURCE_BYTES+1)).into_response(),
                path if path.starts_with("/docs/chain/") || path.starts_with("/docs/bytes/") => {
                    let prefix=if path.starts_with("/docs/bytes/") {"bytes"} else {"chain"};
                    let index=path.rsplit('/').next().unwrap().trim_end_matches(".html").parse::<usize>().unwrap();
                    let filler=if prefix=="bytes" {"X".repeat(1800*1024)} else {String::new()};
                    axum::response::Html(format!("<h1>Documentation {index}</h1>{filler}<a href='/docs/{prefix}/{}.html'>API reference</a>",index+1)).into_response()
                },
                "/docs/openapi.yml" | "/product/openapi.yml" => axum::Json(json!({"openapi":"3.0.3","info":{"title":"Complete fixture API","version":"1"},"servers":[{"url":"https://{tenant}.service.example.org/api","variables":{"tenant":{"default":"public","enum":["public","sandbox"]}}}],"components":{"securitySchemes":{"key":{"type":"apiKey","in":"header","name":"X-API-Key"}}},"security":[{"key":[]}],"paths":{"/widgets":{"get":{"operationId":"list_widgets"},"post":{"operationId":"create_widget"}},"/admin/reset":{"delete":{"operationId":"admin_reset"}}}})).into_response(),
                _ => (axum::http::StatusCode::NOT_FOUND,"not documentation").into_response(),
            }
        }
    });
    let worker = tokio::spawn(async move {
        axum_server::from_tcp_rustls(socket, tls)
            .serve(router.into_make_service())
            .await
            .unwrap();
    });
    let logical: IpAddr = "93.184.216.34".parse().unwrap();
    Site {
        url: format!("https://docs.public.example.org:{port}"),
        requests,
        product_requests,
        worker,
        network: public_sources::FixtureNetwork {
            answers: Arc::new(Mutex::new(
                [
                    "docs.public.example.org",
                    "public-service.example.org",
                    "configured.public.example.org",
                    "configured.public.example.org.",
                    "artifacts.public.example.org",
                ]
                .into_iter()
                .map(|host| (host.to_owned(), vec![vec![logical]]))
                .collect(),
            )),
            dial: HashMap::from([(logical, IpAddr::V4(Ipv4Addr::LOCALHOST))]),
            root: Some(root),
        },
    }
}
fn policy_target(case: &str, port: u16) -> String {
    match case {
        "same" => "/product/reset".into(),
        "cross" => format!("https://public-service.example.org:{port}/reset"),
        "alias" => format!("https://configured.public.example.org.:{port}/product/openapi.yml"),
        "prefix" => "/docs-neighbor/product/reset".into(),
        "encoded" => "/docs/%252e%252e%252fproduct/reset".into(),
        "separator" => "/docs/%2F..%2Fproduct/reset".into(),
        "known" | "bound" => {
            format!("https://configured.public.example.org:{port}/product/openapi.yml")
        }
        _ => panic!("unknown scope test case"),
    }
}
fn configured_product(state: &AppState, origin: &str, binding_only: bool) {
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let declared = if binding_only {
        "https://declared.public.example.org/api".to_owned()
    } else {
        format!("{origin}/api")
    };
    let mut definition=super::super::import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Known configured product","version":"1"},"servers":[{"url":declared}],"security":[],"paths":{"/health":{"get":{"operationId":"health"}}}}).to_string()).unwrap();
    definition["operations"][0]["read_only"] = json!(true);
    definition["test_operation"] = json!("health");
    let record = rt.save(None, definition).unwrap();
    if binding_only {
        let mut definition = record.draft;
        definition["endpoint_binding_required"] = json!(true);
        definition["endpoint_binding"] = json!({"server_scope":record.authentication["endpoint_options"][0]["scope"],"api_base_url":format!("{origin}/api"),"insecure_http_acknowledged":false});
        let record = rt.save(Some(record.id), definition).unwrap();
        assert!(!record.configured && !record.enabled && !record.tested);
    } else {
        let record = rt
            .configure(&record.id, json!({"reviewed_reads":["health"]}), json!({}))
            .unwrap();
        assert!(record.configured && !record.enabled && !record.tested);
    }
}

fn controller() -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sessions.db");
    let mut state = AppState::new(crate::db::open_and_migrate(&db).unwrap(), db);
    state.vault = Arc::new(VaultState::new(
        Arc::new(crate::vault::InMemoryKeyringStore::new()),
        Duration::from_secs(600),
    ));
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    state.agent = Arc::new(AgentBridge::new(
        root.join("sidecar/.venv/bin/python")
            .to_string_lossy()
            .into_owned(),
        vec![
            "-I".into(),
            root.join("sidecar/tests/fixtures/discovery_sidecar.py")
                .to_string_lossy()
                .into_owned(),
            "--builder-observation-file".into(),
            dir.path()
                .join("model.jsonl")
                .to_string_lossy()
                .into_owned(),
        ],
    ));
    (state, dir)
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn public_builder_discovers_late_ordinary_anchors_and_imports_the_complete_native_catalog() {
    let docs = site().await;
    let (state, dir) = controller();
    public_sources::set_controller_environment(&state, docs.network.clone());
    let result = build(
        &state,
        None,
        None,
        "Build the full documented catalog".into(),
        vec![json!({"url":format!("{}/docs/index.html",docs.url),"kind":"discover"})],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(result["status"], "completed", "{}", result["reply"]);
    assert_eq!(
        docs.requests.lock().as_slice(),
        [
            "/docs/index.html",
            "/docs/reference.html",
            "/docs/openapi.yml"
        ],
        "only native-issued documentation links may be fetched; no product calls"
    );
    let operations = result["definition"]["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 3);
    for id in ["list_widgets", "create_widget", "admin_reset"] {
        assert!(operations.iter().any(|op| op["id"] == id));
    }
    assert_eq!(
        result["definition"]["servers"][0],
        "https://{tenant}.service.example.org/api"
    );
    assert_eq!(
        operations[0]["effective_servers"][0]["variables"]["tenant"],
        json!({"default":"public","enum":["public","sandbox"]})
    );
    assert_eq!(result["definition"]["endpoint_binding_required"], true);
    assert_eq!(result["record"]["enabled"], false);
    assert!(result["record"]["active"].is_null());
    assert_eq!(result["record"]["tested"], false);
    let observations = std::fs::read_to_string(dir.path().join("model.jsonl")).unwrap();
    let all = observations
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        all.len(),
        3,
        "normal purpose/metadata role must still execute after discovery"
    );
    let rows = all
        .iter()
        .filter(|row| row["method"] == "agent.custom_integration_discovery_step")
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        all[0]["pid"], all[2]["pid"],
        "discovery and metadata use the same unsealed private owner"
    );
    assert_eq!(
        rows[0]["pid"], rows[1]["pid"],
        "repeated decisions reuse the same owned private process"
    );
    assert_eq!(rows[0]["context"]["current_page"]["truncated"], true);
    assert_eq!(rows[0]["context"]["links"][0]["label"], "API reference");
    assert_eq!(
        rows[1]["context"]["links"][0]["label"],
        "Download OpenAPI spec"
    );
    let documents = result["record"]["builder"]["documents"].as_array().unwrap();
    assert_eq!(
        documents[2]["source_uri"],
        format!(
            "https://artifacts.public.example.org:{}/docs/openapi.yml",
            url::Url::parse(&docs.url).unwrap().port().unwrap()
        ),
        "a separate public documentation artifact origin remains allowed"
    );
    assert!(docs.product_requests.lock().is_empty());
    assert_eq!(
        documents
            .iter()
            .filter(|d| d["evidence_kind"] == "navigation_only")
            .count(),
        2
    );
    assert_eq!(documents.iter().filter(|d| d["kind"] == "prose").count(), 0);
    assert!(documents
        .iter()
        .filter(|d| d["kind"] == "discovery")
        .all(|d| d.get("text").is_none()
            && d["snapshot_kind"] == "bounded_navigation_not_exact_replay"));
    if let Ok(url) = std::env::var("DOC_DISCOVERY_NATIVE_LIVE_URL") {
        live_public_documentation_probe(&url).await;
    }
}

/// Explicit opt-in public-network probe, never routine CI or an actual GUI/model-quality claim.
async fn live_public_documentation_probe(seed: &str) {
    const REFERENCE: &str = "https://docs.n8n.io/connect/n8n-api/api-reference";
    const SPEC: &str = "https://n8n-openapi-dfb.pages.dev/v1/openapi.yml";
    const SNAPSHOT_HASH: &str = "5b940cc6a0111aa592b68dca4f5b35e03859b77e5c664591c4da92e5c8809d28";
    assert_eq!(
        seed, "https://docs.n8n.io/connect/n8n-api",
        "the opt-in authorizes public documentation only"
    );
    let (state, directory) = controller();
    // No source_environment: real anonymous HTTPS/TLS/DNS/pinning, with only the model stubbed.
    let result = build(
        &state,
        None,
        None,
        "Build the complete documented API catalog".into(),
        vec![json!({"url":seed,"kind":"discover"})],
        vec![],
    )
    .await
    .unwrap();
    let documents = result["record"]["builder"]["documents"].as_array().unwrap();
    let uris = documents
        .iter()
        .filter_map(|doc| doc["source_uri"].as_str())
        .map(|uri| uri.trim_end_matches('/'))
        .collect::<Vec<_>>();
    eprintln!(
        "OPT-IN native public-doc probe: status={} sources={uris:?} reply={}",
        result["status"], result["reply"]
    );
    assert_eq!(
        uris,
        [seed, REFERENCE, SPEC],
        "actual native navigation must reach the complete public specification"
    );
    let spec = &documents[2];
    let text = spec["text"]
        .as_str()
        .expect("the full specification must remain a native snapshot");
    assert_eq!(
        text.len(),
        1_243_155,
        "public specification revision differs from the supplied full snapshot"
    );
    assert_eq!(spec["hash"], SNAPSHOT_HASH);
    assert_eq!(
        format!("{:x}", Sha256::digest(text.as_bytes())),
        SNAPSHOT_HASH,
        "no prose cropping or reconstruction of the full specification"
    );
    let raw: Value = serde_yaml::from_str(text).unwrap();
    let methods = [
        "get", "head", "options", "post", "put", "patch", "delete", "trace",
    ];
    let mut expected = std::collections::BTreeMap::new();
    for (path, item) in raw["paths"].as_object().unwrap() {
        for method in methods {
            if let Some(operation) = item.get(method) {
                expected.insert(
                    (method.to_ascii_uppercase(), path.clone()),
                    operation["operationId"].clone(),
                );
            }
        }
    }
    assert_eq!(
        expected.len(),
        204,
        "the full public specification must retain every operation"
    );
    for doc in documents {
        for event in doc["source_provenance"].as_array().into_iter().flatten() {
            assert!(
                event.get("external_environment").is_none(),
                "production public transport must not be replaced by controlled DNS/TLS"
            );
            if let Some(uri) = event["source_uri"].as_str() {
                assert!(
                    [seed, REFERENCE, SPEC].contains(&uri.trim_end_matches('/')),
                    "only public documentation requests are permitted: {uri}"
                );
            }
        }
    }
    let receipts = std::fs::read_to_string(directory.path().join("model.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let steps = receipts
        .iter()
        .filter(|row| row["method"] == "agent.custom_integration_discovery_step")
        .collect::<Vec<_>>();
    assert_eq!(steps.len(), 2);
    for (row, target) in steps.iter().zip([REFERENCE, SPEC]) {
        assert_eq!(row["decision"]["action"], "follow");
        let selected = row["context"]["links"]
            .as_array()
            .unwrap()
            .iter()
            .find(|link| link["link_id"] == row["decision"]["link_id"])
            .unwrap();
        assert_eq!(selected["url"], target);
    }
    assert_eq!(
        result["status"], "completed",
        "full native coverage must pass without bypassing any source/schema guard: {}",
        result["reply"]
    );
    let definition = &result["definition"];
    let operations = definition["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 204);
    assert_eq!(definition["coverage"]["complete"], true);
    let actual = operations
        .iter()
        .map(|op| {
            (
                (
                    op["method"].as_str().unwrap().to_owned(),
                    op["path"].as_str().unwrap().to_owned(),
                ),
                op["documented_id"].clone(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        actual, expected,
        "no operations or original operation IDs may be discarded"
    );
    assert_eq!(
        operations
            .iter()
            .map(|op| op["id"].as_str().unwrap())
            .collect::<HashSet<_>>()
            .len(),
        204
    );
    assert_eq!(
        definition["servers"],
        json!(raw["servers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|server| server["url"].clone())
            .collect::<Vec<_>>())
    );
    for op in operations {
        let item = &raw["paths"][op["path"].as_str().unwrap()];
        let operation = &item[op["method"].as_str().unwrap().to_ascii_lowercase()];
        let servers = operation
            .get("servers")
            .or_else(|| item.get("servers"))
            .unwrap_or(&raw["servers"]);
        assert_eq!(
            &op["effective_servers"], servers,
            "declared server templates and variables must remain unchanged"
        );
        assert_eq!(op["read_only"], false);
    }
    assert_eq!(definition["endpoint_binding_required"], true);
    assert!(definition["endpoint_binding"].is_null());
    assert!(result["record"]["active"].is_null());
    assert_eq!(result["record"]["enabled"], false);
    assert_eq!(result["record"]["tested"], false);
    assert_eq!(receipts.len(), 3);
    assert!(receipts.iter().all(|row| row["pid"] == receipts[0]["pid"]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn discovery_network_scope_denies_trailing_dns_dot_product_aliases_at_anchors_redirects_and_refs(
) {
    let mut violations = Vec::new();
    for case in ["alias", "redirect-alias", "alias-reference"] {
        let docs = site().await;
        let (state, directory) = controller();
        public_sources::set_controller_environment(&state, docs.network.clone());
        let port = url::Url::parse(&docs.url).unwrap().port().unwrap();
        let artifact = format!("https://configured.public.example.org.:{port}/docs/openapi.yml");
        let control = build(
            &state,
            None,
            None,
            "Import the explicit unconfigured public artifact".into(),
            vec![json!({"url":artifact,"kind":"discover"})],
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(control["status"],"completed","dotted DNS/TLS must actually reach the controlled HTTPS server before an alias exclusion test is meaningful: {}",control["reply"]);
        assert_eq!(
            control["record"]["builder"]["documents"][0]["source_uri"],
            artifact
        );
        assert_eq!(docs.requests.lock().as_slice(), ["/docs/openapi.yml"]);
        assert!(docs.product_requests.lock().is_empty());
        docs.requests.lock().clear();
        configured_product(
            &state,
            &format!("https://configured.public.example.org:{port}"),
            false,
        );
        assert!(
            docs.requests.lock().is_empty(),
            "configuration must not test or contact the product"
        );
        let seed = if case == "alias-reference" {
            format!("{}/docs/policy-alias-reference.json", docs.url)
        } else {
            format!("{}/docs/policy-{case}.html", docs.url)
        };
        let result = build(
            &state,
            None,
            None,
            "Discover documentation without product access".into(),
            vec![json!({"url":seed,"kind":"discover"})],
            vec![],
        )
        .await
        .unwrap();
        let products = docs.product_requests.lock().clone();
        if !products.is_empty() {
            violations.push(format!(
                "{case}: aliased product GETs {products:?}; all HTTP {:?}",
                docs.requests.lock().clone()
            ));
        } else {
            assert_eq!(result["status"], "failed");
            let expected = match case {
                "alias" => vec!["/docs/policy-alias.html"],
                "redirect-alias" => vec![
                    "/docs/policy-redirect-alias.html",
                    "/docs/policy-hop-alias.yml",
                ],
                _ => vec!["/docs/policy-alias-reference.json"],
            };
            assert_eq!(*docs.requests.lock(), expected);
            let observations =
                std::fs::read_to_string(directory.path().join("model.jsonl")).unwrap();
            // The initial artifact control has normal metadata, never an excluded-origin list.
            assert!(
                !observations.contains("configured.public.example.org."),
                "known aliased recipients must not enter the model frontier"
            );
        }
        assert!(result["record"]["active"].is_null());
        assert_eq!(result["record"]["enabled"], false);
        assert_eq!(result["record"]["tested"], false);
    }
    assert!(
        violations.is_empty(),
        "DNS absolute-name spelling must not bypass documentation exclusions:\n{}",
        violations.join("\n")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn discovery_network_scope_blocks_public_product_anchors_redirects_and_reference_targets() {
    let mut violations = Vec::new();
    for case in [
        "same",
        "cross",
        "known",
        "bound",
        "prefix",
        "encoded",
        "separator",
        "redirect-same",
        "redirect-cross",
        "redirect-known",
        "seed-redirect",
        "known-seed",
        "reference",
    ] {
        let docs = site().await;
        let (state, directory) = controller();
        let port = url::Url::parse(&docs.url).unwrap().port().unwrap();
        let product_origin = format!("https://configured.public.example.org:{port}");
        if case.contains("known") || case == "bound" || case == "reference" {
            configured_product(&state, &product_origin, case == "bound");
        }
        assert!(
            docs.requests.lock().is_empty(),
            "normal configuration cannot make a product request"
        );
        public_sources::set_controller_environment(&state, docs.network.clone());
        let seed = if case == "known-seed" {
            format!("{product_origin}/product/openapi.yml")
        } else if case == "reference" {
            format!("{}/docs/policy-reference.json", docs.url)
        } else {
            format!("{}/docs/policy-{case}.html", docs.url)
        };
        let result = build(
            &state,
            None,
            None,
            "Find the complete documentation specification".into(),
            vec![json!({"url":seed,"kind":"discover"})],
            vec![],
        )
        .await
        .unwrap();
        let products = docs.product_requests.lock().clone();
        if !products.is_empty() {
            violations.push(format!(
                "{case}: forbidden product GETs {products:?}; all requests {:?}",
                docs.requests.lock().clone()
            ));
        }
        assert!(result["record"]["active"].is_null());
        assert_eq!(result["record"]["enabled"], false);
        assert_eq!(result["record"]["tested"], false);
        if products.is_empty() {
            assert_eq!(
                result["status"], "failed",
                "blocked out-of-scope links must not produce a complete catalog"
            );
            assert!(!result["questions"].as_array().unwrap().is_empty());
            let expected = if case == "known-seed" {
                vec![]
            } else if let Some(kind) = case.strip_prefix("redirect-") {
                vec![
                    format!("/docs/policy-{case}.html"),
                    format!("/docs/policy-hop-{kind}.yml"),
                ]
            } else if case == "reference" {
                vec!["/docs/policy-reference.json".into()]
            } else {
                vec![format!("/docs/policy-{case}.html")]
            };
            assert_eq!(
                *docs.requests.lock(),
                expected,
                "only authorized documentation hops may reach HTTPS"
            );
            if case.contains("known") || case == "bound" || case == "reference" {
                let receipt = std::fs::read_to_string(directory.path().join("model.jsonl"))
                    .unwrap_or_default();
                assert!(
                    !receipt.contains("configured.public.example.org"),
                    "private excluded-recipient set must never enter model context/frontier"
                );
            }
        }
    }
    assert!(
        violations.is_empty(),
        "documentation network scope is native authority, not model intent:\n{}",
        violations.join("\n")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn discovery_network_scope_rechecks_product_origins_after_each_model_wait() {
    let docs = site().await;
    let (state, directory) = controller();
    public_sources::set_controller_environment(&state, docs.network.clone());
    let state = Arc::new(state);
    let run = state.clone();
    let job = uuid::Uuid::new_v4().to_string();
    let run_job = job.clone();
    let seed = format!("{}/docs/late-policy-known.html", docs.url);
    let pending = tokio::spawn(async move {
        build(
            &run,
            None,
            Some(run_job),
            "Find the full public specification".into(),
            vec![json!({"url":seed,"kind":"discover"})],
            vec![],
        )
        .await
    });
    wait_for_decisions(directory.path(), 1).await;
    let port = url::Url::parse(&docs.url).unwrap().port().unwrap();
    configured_product(
        &state,
        &format!("https://configured.public.example.org:{port}"),
        false,
    );
    let result = pending.await.unwrap().unwrap();
    assert!(
        docs.product_requests.lock().is_empty(),
        "a product configured while the model was choosing must be blocked before the next GET"
    );
    assert_eq!(
        docs.requests.lock().as_slice(),
        ["/docs/late-policy-known.html"]
    );
    assert_eq!(result["status"], "failed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn discovery_follows_only_ordinary_anchors_not_embedded_configuration_or_script_strings() {
    let docs = site().await;
    let (state, dir) = controller();
    public_sources::set_controller_environment(&state, docs.network.clone());
    let result = build(
        &state,
        None,
        None,
        "Find the complete API specification".into(),
        vec![json!({"url":format!("{}/docs/non-anchor.html",docs.url),"kind":"discover"})],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(
        docs.requests.lock().as_slice(),
        ["/docs/non-anchor.html"],
        "data-href, quoted attribute values, comments and scripts are not ordinary anchors"
    );
    assert_eq!(result["status"], "failed");
    assert!(!result["questions"].as_array().unwrap().is_empty());
    let receipt = std::fs::read_to_string(dir.path().join("model.jsonl")).unwrap();
    let row: Value = serde_json::from_str(receipt.lines().next().unwrap()).unwrap();
    assert_eq!(row["context"]["links"], json!([]));
    assert_eq!(receipt.lines().count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn discovery_rejects_unissued_decisions_unsafe_destinations_and_dns_rebinding_without_product_calls(
) {
    for path in [
        "docs/invalid-id.html",
        "docs/extra-field.html",
        "docs/unsafe.html",
        "docs/index.html",
    ] {
        let docs = site().await;
        let (state, dir) = controller();
        if path == "docs/index.html" {
            docs.network.answers.lock().insert(
                "docs.public.example.org".into(),
                vec![
                    vec!["93.184.216.34".parse().unwrap()],
                    vec!["127.0.0.1".parse().unwrap()],
                ],
            );
        }
        public_sources::set_controller_environment(&state, docs.network.clone());
        let result = build(
            &state,
            None,
            None,
            "Discover the complete public contract".into(),
            vec![json!({"url":format!("{}/{path}",docs.url),"kind":"discover"})],
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(result["status"], "failed", "{path}: {}", result["reply"]);
        assert_eq!(docs.requests.lock().as_slice(), [format!("/{path}")]);
        assert!(result["definition"]["operations"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(result["record"]["enabled"], false);
        assert!(result["record"]["active"].is_null());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("model.jsonl"))
                .unwrap()
                .lines()
                .count(),
            1,
            "invalid decisions cannot trigger a second RPC or metadata generation"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn structured_and_caller_forged_navigation_roles_never_fall_back_to_discovery() {
    for input in [
        json!({"name":"broken.json","text":"{\"openapi\":","kind":"discovery","evidence_kind":"navigation_only"}),
        json!({"name":"broken.yaml","text":"openapi: [","kind":"discover"}),
    ] {
        let (state, dir) = controller();
        let result = build(
            &state,
            None,
            None,
            "Build a full catalog".into(),
            vec![input],
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(result["status"], "failed");
        assert!(!dir.path().join("model.jsonl").exists());
    }
    let docs = site().await;
    for (path, kind) in [
        ("docs/index.html", "structured"),
        ("docs/malformed.json", "discover"),
    ] {
        let (state, dir) = controller();
        public_sources::set_controller_environment(&state, docs.network.clone());
        let result = build(
            &state,
            None,
            None,
            "Build a full catalog".into(),
            vec![json!({"url":format!("{}/{path}",docs.url),"kind":kind})],
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(result["status"], "failed");
        assert!(!dir.path().join("model.jsonl").exists());
    }
    assert_eq!(
        docs.requests.lock().as_slice(),
        ["/docs/index.html", "/docs/malformed.json"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn caller_forged_navigation_roles_cannot_discount_the_primary_source_request_budget() {
    let docs = site().await;
    let (state, dir) = controller();
    public_sources::set_controller_environment(&state, docs.network.clone());
    let documents=(0..17).map(|_|json!({"url":format!("{}/docs/openapi.yml",docs.url),"kind":"discovery","evidence_kind":"navigation_only"})).collect();
    let result = build(
        &state,
        None,
        None,
        "Build all documented operations".into(),
        documents,
        vec![],
    )
    .await;
    assert!(
        result.is_err()
            || result
                .as_ref()
                .is_ok_and(|value| value["status"] == "failed")
    );
    assert!(
        docs.requests.lock().is_empty(),
        "caller role labels must never expand the sixteen-primary-source HTTP budget"
    );
    assert!(!dir.path().join("model.jsonl").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn discovery_shares_byte_and_model_decision_budgets_across_every_hop() {
    for (path, requests, decisions, diagnostic) in [
        ("docs/too-large.html", 1, 0, "2 MiB"),
        ("docs/bytes/0.html", 5, 4, "8 MiB"),
        ("docs/chain/0.html", 9, 8, "eight"),
    ] {
        let docs = site().await;
        let (state, dir) = controller();
        public_sources::set_controller_environment(&state, docs.network.clone());
        let result = build(
            &state,
            None,
            None,
            "Discover the complete specification".into(),
            vec![json!({"url":format!("{}/{path}",docs.url),"kind":"discover"})],
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(
            result["status"], "failed",
            "budget exhaustion must never publish partial contracts"
        );
        assert_eq!(
            docs.requests.lock().len(),
            requests,
            "{path}: budgets must not reset per hop"
        );
        let receipt = std::fs::read_to_string(dir.path().join("model.jsonl")).unwrap_or_default();
        assert_eq!(receipt.lines().count(), decisions, "{path}");
        assert!(result["definition"]["operations"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(!result["questions"].as_array().unwrap().is_empty());
        assert!(
            result["record"]["builder"]["documents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|doc| doc["source_collection_error"]
                    .as_str()
                    .is_some_and(|error| error.contains(diagnostic))),
            "{path}: {}",
            result["reply"]
        );
    }
}

#[cfg(unix)]
struct OwnerCleanup(Arc<crate::bridge::SidecarSupervisor>);
#[cfg(unix)]
impl Drop for OwnerCleanup {
    fn drop(&mut self) {
        let _ = self
            .0
            .fixture_stop_fault(crate::bridge::FixtureStopFault::Clear);
        let _ = self.0.try_shutdown_permanently();
    }
}
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn discovery_and_metadata_share_an_owner_and_no_candidate_publishes_before_confirmed_reap() {
    use crate::bridge::FixtureStopFault;
    let docs = site().await;
    let (state, dir) = controller();
    public_sources::set_controller_environment(&state, docs.network.clone());
    let state = Arc::new(state);
    let run_state = state.clone();
    let job = uuid::Uuid::new_v4().to_string();
    let run_job = job.clone();
    let url = format!("{}/docs/index.html", docs.url);
    let pending = tokio::spawn(async move {
        build(
            &run_state,
            None,
            Some(run_job),
            "__late_metadata__ Keep all operations".into(),
            vec![json!({"url":url,"kind":"discover"})],
            vec![],
        )
        .await
    });
    wait_for_decisions(dir.path(), 3).await;
    let owner = process_boundary_fixture(&state, &job).unwrap();
    let _cleanup = OwnerCleanup(owner.clone());
    owner
        .fixture_stop_fault(FixtureStopFault::SignalDenied)
        .unwrap();
    let result = pending.await.unwrap().unwrap();
    assert_eq!(result["status"], "cleanup_pending");
    assert!(
        result["definition"]["operations"]
            .as_array()
            .unwrap()
            .is_empty(),
        "the complete native import remains private until actual owner reap"
    );
    assert!(result["record"]["active"].is_null());
    assert_eq!(result["record"]["enabled"], false);
    assert!(
        process_boundary_fixture(&state, &job).is_ok(),
        "registry must retain its actual unreaped owner"
    );
    let rows = std::fs::read_to_string(dir.path().join("model.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row["pid"] == rows[0]["pid"]));
    assert_eq!(
        rows[2]["method"], "agent.custom_integration_builder_turn",
        "normal purpose metadata cannot be silently skipped"
    );
    assert_eq!(
        status(&state, &job, true).unwrap()["status"],
        "cleanup_pending"
    );
    owner.fixture_stop_fault(FixtureStopFault::Clear).unwrap();
    assert_eq!(status(&state, &job, true).unwrap()["status"], "cancelled");
    let record = list(&state)
        .unwrap()
        .into_iter()
        .find(|r| r.builder.as_ref().is_some_and(|b| b["job_id"] == job))
        .unwrap();
    assert!(record.draft["operations"].as_array().unwrap().is_empty());
    assert_eq!(
        docs.requests.lock().as_slice(),
        [
            "/docs/index.html",
            "/docs/reference.html",
            "/docs/openapi.yml"
        ]
    );
}

async fn wait_for_decisions(directory: &Path, count: usize) {
    tokio::time::timeout(Duration::from_secs(25), async {
        loop {
            if std::fs::read_to_string(directory.join("model.jsonl"))
                .ok()
                .is_some_and(|text| {
                    text.lines()
                        .filter(|line| serde_json::from_str::<Value>(line).is_ok())
                        .count()
                        >= count
                })
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("configured discovery model did not reach the expected public-seam decision");
}
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn cancelling_or_dropping_a_repeated_discovery_reaps_one_owner_and_keeps_bounded_evidence_only(
) {
    for dropped in [false, true] {
        let docs = site().await;
        let (state, dir) = controller();
        public_sources::set_controller_environment(&state, docs.network.clone());
        let state = Arc::new(state);
        let run_state = state.clone();
        let job = uuid::Uuid::new_v4().to_string();
        let run_job = job.clone();
        let url = format!("{}/docs/cancel-root.html", docs.url);
        let pending = tokio::spawn(async move {
            build(
                &run_state,
                None,
                Some(run_job),
                "Build a complete catalog".into(),
                vec![json!({"url":url,"kind":"discover"})],
                vec![],
            )
            .await
        });
        wait_for_decisions(dir.path(), 2).await;
        let id = status(&state, &job, false).unwrap()["record_id"]
            .as_str()
            .unwrap()
            .to_owned();
        if dropped {
            pending.abort();
            assert!(pending.await.unwrap_err().is_cancelled());
        } else {
            status(&state, &job, true).unwrap();
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(5), pending)
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap()["status"],
                "cancelled"
            );
        }
        let terminal = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let value = status(&state, &job, false).unwrap();
                if value["status"] != "cleanup_pending" {
                    break value;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            terminal["status"],
            if dropped { "interrupted" } else { "cancelled" }
        );
        let record = list(&state)
            .unwrap()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap();
        assert!(record.draft["operations"].as_array().unwrap().is_empty());
        assert!(record.active.is_none());
        assert!(!record.enabled);
        let builder = record.builder.unwrap();
        let documents = builder["documents"].as_array().unwrap();
        assert_eq!(documents.len(), 2);
        assert!(documents
            .iter()
            .all(|d| d["evidence_kind"] == "navigation_only" && d.get("text").is_none()));
        assert_eq!(
            docs.requests.lock().as_slice(),
            ["/docs/cancel-root.html", "/docs/slow-reference.html"]
        );
        let receipt = std::fs::read_to_string(dir.path().join("model.jsonl")).unwrap();
        let rows = receipt
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["pid"], rows[1]["pid"]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn late_discovery_cannot_overwrite_a_newer_native_draft() {
    let docs = site().await;
    let (state, dir) = controller();
    public_sources::set_controller_environment(&state, docs.network.clone());
    let state = Arc::new(state);
    let run_state = state.clone();
    let job = uuid::Uuid::new_v4().to_string();
    let run_job = job.clone();
    let url = format!("{}/docs/late.html", docs.url);
    let pending = tokio::spawn(async move {
        build(
            &run_state,
            None,
            Some(run_job),
            "Build a complete catalog".into(),
            vec![json!({"url":url,"kind":"discover"})],
            vec![],
        )
        .await
    });
    wait_for_decisions(dir.path(), 1).await;
    let id = status(&state, &job, false).unwrap()["record_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let replacement=super::super::import_openapi(&json!({"openapi":"3.0.3","info":{"title":"Newer explicit native draft","version":"2"},"servers":[{"url":"https://service.example.org"}],"paths":{"/newer":{"get":{"operationId":"newer_native"}}}}).to_string()).unwrap();
    let saved = rt.save(Some(id.clone()), replacement).unwrap();
    let result = pending.await.unwrap();
    assert!(result
        .as_ref()
        .map_or(true, |value| value["status"] != "completed"));
    let record = list(&state)
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert_eq!(record.draft, saved.draft);
    assert_eq!(record.revision, saved.revision);
    assert!(record.active.is_none());
    assert_eq!(
        docs.requests.lock().as_slice(),
        [
            "/docs/late.html",
            "/docs/reference.html",
            "/docs/openapi.yml"
        ]
    );
}
