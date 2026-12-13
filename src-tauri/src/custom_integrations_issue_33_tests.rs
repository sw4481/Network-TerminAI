//! The actual acceptance export must stay within native supported contracts.
use super::*;
use crate::vault::InMemoryKeyringStore;

#[test]
fn actual_acceptance_service_export_retains_all_eight_operations_as_supported_inactive_inventory() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let fixture = root.join("sidecar/tests/fixtures/issue_33_service.py");
    let exported = std::process::Command::new("python3")
        .args([
            "-I",
            "-c",
            "import json,runpy,sys; print(json.dumps(runpy.run_path(sys.argv[1])['document']('https://fixture.invalid','a')))",
        ])
        .arg(&fixture)
        .current_dir(root)
        .output()
        .expect("execute the trusted fixture's existing document helper, not its server main");
    assert!(
        exported.status.success(),
        "actual fixture export failed: {}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let text = String::from_utf8(exported.stdout).unwrap();
    let definition = import_openapi(&text).unwrap();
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
    let operations = record.draft["operations"].as_array().unwrap();
    assert_eq!(
        operations.len(),
        8,
        "retain every documented acceptance operation"
    );
    assert_eq!(record.draft["coverage"]["known_operations"], 8);
    assert_eq!(record.draft["coverage"]["complete"], true);
    let unsupported = operations
        .iter()
        .filter(|operation| operation["unsupported_reason"].is_string())
        .map(|operation| {
            (
                operation["id"].clone(),
                operation["unsupported_reason"].clone(),
            )
        })
        .collect::<Vec<_>>();
    assert!(
        unsupported.is_empty(),
        "the real fixture must document supported write/form/file contracts without loosening native validators: {unsupported:?}"
    );
    assert_eq!(record.draft["coverage"]["unsupported_operations"], 0);
    assert!(operations
        .iter()
        .all(|operation| operation["read_only"] == false));
    for id in ["renameWidget", "submitForm", "uploadProof"] {
        assert!(operations.iter().any(|operation| operation["id"] == id));
    }
    assert!(record.active.is_none());
    assert!(!record.enabled && !record.configured && !record.tested);
}
