//! Regressions at the public native import/save boundary.
use super::*;

fn runtime() -> Runtime {
    Runtime::new(
        Arc::new(Mutex::new(
            crate::db::open_and_migrate(std::path::Path::new(":memory:")).unwrap(),
        )),
        Arc::new(VaultState::new(
            Arc::new(crate::vault::InMemoryKeyringStore::new()),
            Duration::from_secs(600),
        )),
    )
    .unwrap()
}

#[test]
fn expanded_catalog_above_source_limit_imports_and_saves_without_truncation_or_activation() {
    let description = "documentation. ".repeat(60000);
    let source = json!({
        "openapi":"3.0.3", "info":{"title":"Expanded catalog","version":"1"},
        "servers":[{"url":"https://fixture.invalid"}], "security":[],
        "components":{"pathItems":{"Shared":{"get":{"description":description}}}},
        "paths":{
            "/one":{"$ref":"#/components/pathItems/Shared"},
            "/two":{"$ref":"#/components/pathItems/Shared"},
            "/three":{"$ref":"#/components/pathItems/Shared"},
            "/unrelated":{"delete":{"operationId":"unrelated_delete"}}
        }
    });
    let text = source.to_string();
    assert!(text.len() < 2 * 1024 * 1024);
    let result = crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":"expanded.json","text":text}),
    ])
    .expect("the expanded catalog has a separate bounded capacity from the source document");
    let definition = &result["definition"];
    let bytes = serde_json::to_vec(definition).unwrap().len();
    assert!(bytes > 2 * 1024 * 1024 && bytes <= 4 * 1024 * 1024);
    assert_eq!(definition["coverage"]["complete"], true);
    assert_eq!(definition["operations"].as_array().unwrap().len(), 4);
    for operation in definition["operations"].as_array().unwrap() {
        assert_eq!(operation["read_only"], false);
        if operation["method"] == "GET" {
            assert_eq!(operation["documented_contract"]["description"], description);
        }
    }
    let record = runtime().save(None, definition.clone()).unwrap();
    assert_eq!(&record.draft, definition);
    assert!(record.active.is_none() && !record.enabled && !record.configured && !record.tested);
}

#[test]
fn drafts_above_four_mib_and_sources_above_two_mib_are_rejected() {
    let document = json!({
        "openapi":"3.0.3", "info":{"title":"Bounded catalog","version":"1"},
        "servers":[{"url":"https://fixture.invalid"}], "security":[],
        "paths":{"/health":{"get":{"operationId":"health"}}}
    });
    let result = crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":"small.json","text":document.to_string()}),
    ])
    .unwrap();
    let mut definition = result["definition"].clone();
    definition["description"] = json!("x".repeat(4 * 1024 * 1024));
    assert!(runtime()
        .save(None, definition)
        .unwrap_err()
        .contains("Definition exceeds 4 MiB"));
    let error = crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"name":"too-large.json","text":" ".repeat(2 * 1024 * 1024 + 1)}),
    ])
    .unwrap_err();
    assert!(error.contains("exceeds 2097152 bytes") && error.contains("incomplete"));
}

#[test]
#[ignore = "manual replay of a downloaded public specification"]
fn downloaded_specification_imports_and_saves_complete_draft() {
    let path = std::env::var("CCIE_IMPORT_REPLAY")
        .expect("set CCIE_IMPORT_REPLAY to the specification path");
    let text = std::fs::read_to_string(path).unwrap();
    let result = crate::commands::custom_integrations::custom_integrations_import(vec![
        json!({"source_uri":"https://n8n-openapi-dfb.pages.dev/v1/openapi.yml","text":text}),
    ])
    .expect("the supplied n8n documentation should produce a complete native draft");
    let definition = &result["definition"];
    assert_eq!(
        definition["coverage"]["complete"], true,
        "{}",
        definition["warnings"]
    );
    assert_eq!(definition["operations"].as_array().unwrap().len(), 223);
    let record = runtime().save(None, definition.clone()).unwrap();
    assert_eq!(record.draft["operations"].as_array().unwrap().len(), 223);
    assert!(record.active.is_none() && !record.enabled && !record.configured && !record.tested);
}
