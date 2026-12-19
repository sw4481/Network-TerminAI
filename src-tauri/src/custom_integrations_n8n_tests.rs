//! Public native importer/save regressions for lossless shared reference evidence.
use super::*;
use crate::vault::InMemoryKeyringStore;

fn runtime() -> Runtime {
    Runtime::new(
        Arc::new(Mutex::new(
            crate::db::open_and_migrate(std::path::Path::new(":memory:")).unwrap(),
        )),
        Arc::new(VaultState::new(
            Arc::new(InMemoryKeyringStore::new()),
            Duration::from_secs(600),
        )),
    )
    .unwrap()
}

#[test]
fn recursive_json_schemas_preserve_complete_operation_inventory_without_granting_execution() {
    let tree = json!({"type":"object","properties":{"name":{"type":"string"},"children":{"type":"array","items":{"$ref":"#/components/schemas/TreeNode"}}},"required":["name"]});
    let response = json!({"description":"Tree","content":{"application/json":{"schema":{"$ref":"#/components/schemas/TreeNode"}}}});
    let body = json!({"required":true,"content":{"application/json":{"schema":{"$ref":"#/components/schemas/A"}}}});
    let spec = json!({"openapi":"3.0.3","info":{"title":"Recursive schema contracts","version":"1"},"servers":[{"url":"https://fixture.invalid"}],"security":[],"components":{"schemas":{"TreeNode":tree,"A":{"type":"object","properties":{"b":{"$ref":"#/components/schemas/B"}}},"B":{"type":"object","properties":{"a":{"$ref":"#/components/schemas/A"}}}}},"paths":{"/health":{"get":{"operationId":"health"}},"/tree":{"get":{"operationId":"tree","responses":{"200":response}}},"/mutual":{"post":{"operationId":"mutual","requestBody":body}}}});
    let definition = imported(&spec, "recursive-schemas.json");
    assert_eq!(definition["coverage"]["complete"],true,"a known recursive schema is unsupported contract validation, not a hidden operation inventory: {}",definition["warnings"]);
    assert_eq!(definition["operations"].as_array().unwrap().len(), 3);
    assert_eq!(definition["coverage"]["unsupported_operations"], 2);
    for id in ["tree", "mutual"] {
        let operation = definition["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|operation| operation["id"] == id)
            .unwrap();
        assert!(operation["unsupported_reason"].is_string());
        assert_eq!(operation["read_only"], false);
        assert!(
            operation["documented_contract"]
                .to_string()
                .contains("\"$ref\":\"#/components/schemas/"),
            "retain the recursive constraint rather than erase it"
        );
        assert!(operation["source_evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["source_role"] == "reference"
                && row["pointer"]
                    .as_str()
                    .is_some_and(|pointer| pointer.starts_with("/components/schemas/"))));
    }
    let health = definition["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|operation| operation["id"] == "health")
        .unwrap();
    assert!(health["unsupported_reason"].is_null());
    let rt = runtime();
    let mut record = rt.save(None, definition).unwrap();
    assert!(record.active.is_none() && !record.enabled);
    let operation = record.draft["operations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|operation| operation["id"] == "tree")
        .unwrap();
    operation["read_only"] = json!(true);
    record.draft["test_operation"] = json!("tree");
    rt.save(Some(record.id.clone()), record.draft).unwrap();
    assert!(
        rt.configure(&record.id, json!({"reviewed_reads":["tree"]}), json!({}))
            .is_err(),
        "manually reviewing a read cannot authorize an unsupported recursive contract"
    );
}

#[test]
fn non_structural_reference_cycles_remain_incomplete_and_preserve_unrelated_operation_inventory() {
    for kind in [
        "PathItem",
        "Response",
        "Parameter",
        "RequestBody",
        "SchemaAlias",
    ] {
        let mut spec = json!({"openapi":"3.0.3","info":{"title":"Non-schema cycles","version":"1"},"servers":[{"url":"https://fixture.invalid"}],"security":[],"paths":{"/health":{"get":{"operationId":"health"}}}});
        match kind {
            "PathItem" => {
                spec["components"] =
                    json!({"pathItems":{"Loop":{"$ref":"#/components/pathItems/Loop"}}});
                spec["paths"]["/cycle"] = json!({"$ref":"#/components/pathItems/Loop"});
            }
            "Response" => {
                spec["components"] =
                    json!({"responses":{"Loop":{"$ref":"#/components/responses/Loop"}}});
                spec["paths"]["/cycle"] = json!({"get":{"operationId":"cycle","responses":{"200":{"$ref":"#/components/responses/Loop"}}}});
            }
            "Parameter" => {
                spec["components"] =
                    json!({"parameters":{"Loop":{"$ref":"#/components/parameters/Loop"}}});
                spec["paths"]["/cycle"] = json!({"get":{"operationId":"cycle","parameters":[{"$ref":"#/components/parameters/Loop"}]}});
            }
            "SchemaAlias" => {
                spec["components"] = json!({"schemas":{"A":{"$ref":"#/components/schemas/B"},"B":{"$ref":"#/components/schemas/A"}}});
                spec["paths"]["/cycle"] = json!({"get":{"operationId":"cycle","responses":{"200":{"description":"alias-only cycle","content":{"application/json":{"schema":{"$ref":"#/components/schemas/A"}}}}}}});
            }
            _ => {
                spec["components"] =
                    json!({"requestBodies":{"Loop":{"$ref":"#/components/requestBodies/Loop"}}});
                spec["paths"]["/cycle"] = json!({"post":{"operationId":"cycle","requestBody":{"$ref":"#/components/requestBodies/Loop"}}});
            }
        }
        let definition = imported(&spec, "non-schema-cycle.json");
        assert_eq!(
            definition["coverage"]["complete"], false,
            "{kind} cycles can hide contract/operation structure and must remain incomplete"
        );
        assert!(definition["warnings"]
            .to_string()
            .to_ascii_lowercase()
            .contains("cyclic"));
        assert!(definition["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|operation| operation["id"] == "health"));
    }
}

fn shared_responses() -> Value {
    let responses = (200..260)
        .map(|status| (status.to_string(), json!({"description":"Shared response"})))
        .collect::<serde_json::Map<String, Value>>();
    let references = (200..260)
        .map(|status| {
            (
                status.to_string(),
                json!({"$ref":format!("#/components/responses/{status}")}),
            )
        })
        .collect::<serde_json::Map<String, Value>>();
    let mut paths = (0..160)
        .map(|index| {
            (
                format!("/items/{index}"),
                json!({"get":{"operationId":format!("list_{index}"),"responses":references}}),
            )
        })
        .collect::<serde_json::Map<String, Value>>();
    paths.insert(
        "/unrelated/admin".into(),
        json!({"delete":{"operationId":"unrelated_admin"}}),
    );
    json!({"openapi":"3.0.3","info":{"title":"Shared provenance, not shared authority","version":"1"},"servers":[{"url":"https://fixture.invalid"}],"security":[],"components":{"responses":responses},"paths":paths})
}

fn imported(spec: &Value, name: &str) -> Value {
    crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":name,"text":spec.to_string()}),
    ])
    .unwrap()["definition"]
        .clone()
}

#[test]
fn shared_reference_provenance_fits_the_existing_definition_bound_without_dropping_any_contract() {
    let spec = shared_responses();
    let text = spec.to_string();
    assert!(text.len() < 2 * 1024 * 1024);
    let result=crate::commands::custom_integrations::custom_integrations_import(vec![json!({"name":"shared-responses.json","text":text})]).expect("small shared response contracts cannot exhaust the definition budget by copying reference provenance");
    let definition = result["definition"].clone();
    assert_eq!(
        definition["reference_evidence"].as_object().unwrap().len(),
        60,
        "index each full reference once, not each operation occurrence"
    );
    assert_eq!(definition["coverage"]["complete"], true);
    assert_eq!(definition["operations"].as_array().unwrap().len(), 161);
    for operation in definition["operations"].as_array().unwrap() {
        assert_eq!(operation["read_only"], false);
        if operation["method"] == "GET" {
            assert_eq!(
                operation["documented_contract"]["responses"], spec["components"]["responses"],
                "every full resolved response contract stays intact"
            );
        }
        assert!(operation["source_evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["source_role"] == "primary"
                && row["source"] == "shared-responses.json"
                && row["hash"].as_str().is_some_and(|hash| hash.len() == 64)));
    }
    assert!(definition["operations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|operation| operation["id"] == "unrelated_admin"));
    let record = runtime().save(None, definition).unwrap();
    assert!(serde_json::to_vec(&record.draft).unwrap().len() <= 2 * 1024 * 1024);
    assert!(record.active.is_none() && !record.enabled && !record.configured && !record.tested);
}

#[test]
fn indexed_reference_ids_are_stable_and_public_save_rejects_tampering_or_dangling_slots() {
    let spec = shared_responses();
    let definition = imported(&spec, "same-source.json");
    assert_eq!(
        definition["reference_evidence"],
        imported(&spec, "same-source.json")["reference_evidence"]
    );
    let registry = definition["reference_evidence"].as_object().unwrap();
    assert_eq!(registry.len(), 60);
    let (id, row) = registry.iter().next().unwrap();
    assert_eq!(id.len(), 64);
    assert_eq!(row["source_role"], "reference");
    assert_eq!(row["source"], "same-source.json");
    let (operation_index, evidence_index) = definition["operations"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .find_map(|(oi, operation)| {
            operation["source_evidence"]
                .as_array()
                .unwrap()
                .iter()
                .position(|evidence| evidence.get("reference_id").is_some())
                .map(|ei| (oi, ei))
        })
        .unwrap();
    let rt = runtime();
    rt.save(None, definition.clone()).unwrap();
    let mut tampered = definition.clone();
    tampered["reference_evidence"][id]["pointer"] = json!("/tampered");
    assert!(rt
        .save(None, tampered)
        .unwrap_err()
        .contains("reference evidence"));
    let mut dangling = definition.clone();
    dangling["operations"][operation_index]["source_evidence"][evidence_index]["reference_id"] =
        json!("0".repeat(64));
    assert!(rt
        .save(None, dangling)
        .unwrap_err()
        .contains("reference evidence"));
    let mut missing = definition.clone();
    missing
        .as_object_mut()
        .unwrap()
        .remove("reference_evidence");
    assert!(rt
        .save(None, missing)
        .unwrap_err()
        .contains("reference evidence"));
    let mut promoted = definition.clone();
    promoted["operations"][operation_index]["source_evidence"][evidence_index]["source_role"] =
        json!("primary");
    assert!(rt
        .save(None, promoted)
        .unwrap_err()
        .contains("reference evidence"));
    let mut shadowed = definition;
    shadowed["operations"][operation_index]["source_evidence"][evidence_index]["source"] =
        json!("untrusted-primary.json");
    assert!(rt
        .save(None, shadowed)
        .unwrap_err()
        .contains("reference evidence"));
}

#[test]
fn small_legacy_inline_reference_evidence_remains_exactly_inline_and_readable() {
    let mut spec = shared_responses();
    spec["paths"]
        .as_object_mut()
        .unwrap()
        .retain(|path, _| path == "/items/0");
    let definition = imported(&spec, "legacy-inline.json");
    assert!(definition.get("reference_evidence").is_none());
    let evidence = definition["operations"][0]["source_evidence"]
        .as_array()
        .unwrap();
    assert_eq!(evidence.len(), 61);
    assert!(evidence.iter().all(|row| row.get("reference_id").is_none()
        && row["source"] == "legacy-inline.json"
        && row["hash"].as_str().is_some_and(|hash| hash.len() == 64)));
    let mut legacy = definition;
    for row in legacy["operations"][0]["source_evidence"]
        .as_array_mut()
        .unwrap()
    {
        row.as_object_mut().unwrap().remove("source_role");
    }
    assert!(
        runtime().save(None, legacy).is_ok(),
        "legacy unindexed evidence keeps its preexisting semantics"
    );
}

#[test]
fn merged_small_sources_compact_only_provenance_when_the_combined_envelope_needs_it() {
    let mut first = shared_responses();
    let mut second = first.clone();
    first["paths"].as_object_mut().unwrap().retain(|path, _| {
        path == "/unrelated/admin"
            || path
                .strip_prefix("/items/")
                .and_then(|n| n.parse::<usize>().ok())
                .is_some_and(|n| n < 80)
    });
    second["paths"].as_object_mut().unwrap().retain(|path, _| {
        path.strip_prefix("/items/")
            .and_then(|n| n.parse::<usize>().ok())
            .is_some_and(|n| n >= 80)
    });
    assert!(imported(&first, "part-a.json")
        .get("reference_evidence")
        .is_none());
    assert!(imported(&second, "part-b.json")
        .get("reference_evidence")
        .is_none());
    let combined = crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":"part-a.json","text":first.to_string()}),
        json!({"name":"part-b.json","text":second.to_string()}),
    ])
    .unwrap()["definition"]
        .clone();
    assert_eq!(combined["operations"].as_array().unwrap().len(), 161);
    assert_eq!(
        combined["reference_evidence"].as_object().unwrap().len(),
        120
    );
    assert_eq!(combined["coverage"]["complete"], true);
    assert!(runtime().save(None, combined).is_ok());
    let large = shared_responses();
    let mut extra = large.clone();
    extra["paths"] = json!({"/extra":{"get":{"operationId":"extra"}}});
    let combined = crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":"indexed.json","text":large.to_string()}),
        json!({"name":"extra.json","text":extra.to_string()}),
    ])
    .unwrap()["definition"]
        .clone();
    assert_eq!(combined["operations"].as_array().unwrap().len(), 162);
    assert_eq!(
        combined["reference_evidence"].as_object().unwrap().len(),
        60
    );
    assert!(runtime().save(None, combined).is_ok());
}

#[test]
fn genuine_large_resolved_contracts_still_exceed_the_existing_bound_after_evidence_interning() {
    let mut spec = shared_responses();
    spec["paths"] = json!({"/one":{"$ref":"#/components/pathItems/Large"},"/two":{"$ref":"#/components/pathItems/Large"},"/three":{"$ref":"#/components/pathItems/Large"},"/four":{"$ref":"#/components/pathItems/Large"},"/five":{"$ref":"#/components/pathItems/Large"}});
    spec["components"] =
        json!({"pathItems":{"Large":{"get":{"description":"documentation. ".repeat(60000)}}}});
    let text = spec.to_string();
    assert!(text.len() < 2 * 1024 * 1024);
    let error = crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":"genuinely-large.json","text":text}),
    ])
    .unwrap_err();
    assert!(error.contains("limit") && error.contains("incomplete"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn prose_revision_retains_indexed_structured_catalog_and_never_promotes_reference_slots() {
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
            root.join("sidecar/tests/fixtures/issue_30_sidecar.py")
                .to_string_lossy()
                .into_owned(),
        ],
    ));
    let definition = imported(&shared_responses(), "retained-indexed.json");
    let registry = definition["reference_evidence"].clone();
    let rt = Runtime::new(state.db.clone(), state.vault.clone()).unwrap();
    let id = rt.save(None, definition).unwrap().id;
    let read="Service: Inventory API.\nVersion: 1.0.0.\nBase URL: https://fixture.invalid\nAuthentication: HTTP Basic.\nGET /widgets lists widgets.\nParameter tenant: in=query type=string required=true.\nGET /widgets returns 200 application/json type=object.\n";
    let write="POST /admin/reset resets the service.\nPOST /admin/reset request body required=true content-type=application/json type=object, property reason type=string required=true.\nPOST /admin/reset returns 200 application/json type=object.\n";
    let revised = builder::build(
        &state,
        Some(id),
        None,
        "__prose_builder__".into(),
        vec![
            json!({"name":"read.txt","text":read,"kind":"prose"}),
            json!({"name":"write.txt","text":write,"kind":"prose"}),
        ],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(revised["status"], "completed", "{}", revised["reply"]);
    assert_eq!(
        revised["definition"]["operations"]
            .as_array()
            .unwrap()
            .len(),
        163
    );
    assert_eq!(revised["definition"]["reference_evidence"], registry);
    for operation in revised["definition"]["operations"].as_array().unwrap() {
        assert_eq!(operation["read_only"], false);
        if operation["path"]
            .as_str()
            .is_some_and(|path| path.starts_with("/items/"))
        {
            assert_ne!(operation["prose_grounded"], true);
            assert!(operation["source_evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["source_role"] == "primary"
                    && row["source"] == "retained-indexed.json"));
        }
    }
    assert!(rt.list().unwrap()[0].active.is_none());
}
