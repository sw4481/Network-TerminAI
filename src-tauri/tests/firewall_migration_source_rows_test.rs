//! Synthetic owned-job admission checks; never read an application profile or real source.
#![allow(dead_code)]
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[path = "../src/vault/lock.rs"]
pub mod existing_lock;
pub mod vault {
    pub use crate::{existing_aead as aead, existing_lock::VaultLock};
}
#[path = "../src/courses/artifacts.rs"]
pub mod course_artifacts;
pub mod courses {
    pub use crate::course_artifacts as artifacts;
}
#[path = "../src/firewall_migration/analysis_body.rs"]
pub mod analysis_body;
#[path = "../src/firewall_migration/analysis_protocol.rs"]
pub mod analysis_protocol;
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact;
#[path = "../src/firewall_migration/bootstrap.rs"]
pub mod bootstrap;
#[path = "../src/firewall_migration/bootstrap_flow.rs"]
pub mod bootstrap_flow;
#[path = "../src/firewall_migration/controller.rs"]
pub mod controller;
#[path = "../src/firewall_migration/files.rs"]
pub mod files;
#[path = "../src/firewall_migration/intake.rs"]
pub mod intake;
#[path = "../src/firewall_migration/review_worker.rs"]
pub mod review_worker;
#[path = "../src/firewall_migration/runtime.rs"]
pub mod runtime;
#[path = "../src/firewall_migration/runtime_lease.rs"]
pub mod runtime_lease;
#[path = "../src/firewall_migration/service.rs"]
pub mod service;
#[path = "../src/firewall_migration/source_evidence.rs"]
mod source_evidence;
#[path = "../src/firewall_migration/store.rs"]
pub mod store;
pub mod firewall_migration {
    pub use crate::{
        analysis_body, analysis_protocol, artifact, bootstrap, bootstrap_flow, controller, files,
        intake, review_worker, runtime, runtime_lease, service, store,
    };
}
#[path = "../src/firewall_migration/access.rs"]
mod access;
#[path = "../src/firewall_migration/facade.rs"]
mod facade;
#[path = "../src/firewall_migration/response.rs"]
mod response;

#[cfg(unix)]
#[test]
fn exact_finished_source_result_inputs_and_vault_are_required_for_source_rows() {
    use serde_json::json;
    use std::{
        os::unix::fs::PermissionsExt,
        sync::{atomic::AtomicBool, Arc},
        time::{Duration, Instant},
    };
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let c = rusqlite::Connection::open(dir.path().join("metadata.sqlite")).unwrap();
    c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    for sql in [
        include_str!("../migrations/V0041__vault_and_recordings.sql"),
        include_str!("../migrations/V0110__firewall_migration.sql"),
        include_str!("../migrations/V0111__firewall_migration_bootstrap.sql"),
        include_str!("../migrations/V0112__firewall_migration_cleanup.sql"),
        include_str!("../migrations/V0113__firewall_migration_diagnostics.sql"),
    ] {
        c.execute_batch(sql).unwrap();
    }
    c.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES ('synthetic','synthetic','{}',?1)",
        [vec![0u8; 16]]).unwrap();
    let db = Arc::new(parking_lot::Mutex::new(c));
    let vault = Arc::new(vault::VaultLock::new(Duration::from_secs(600)));
    vault.unlock(
        "synthetic",
        zeroize::Zeroizing::new([7; 32]),
        "synthetic".into(),
    );
    let python = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/.venv/bin/python");
    let core = facade::Core::new_attested(db.clone(), vault.clone(), python).unwrap();
    let repo = store::Store::new(db.clone()).unwrap();
    repo.create_project("p", "synthetic", 1).unwrap();
    repo.reserve_owner("p", "s", store::Owner::Snapshot)
        .unwrap();
    let service = service::Service::new(
        repo.clone(),
        files::Store::new(dir.path().join("firewall-migration/artifacts")).unwrap(),
        vault.clone(),
    );
    let source = b"config global\nconfig firewall address\nedit host\nset subnet 192.0.2.0 255.255.255.0\nnext\nend\nend\n";
    service
        .publish(
            &service::Publication {
                project_id: "p",
                artifact_id: "source",
                owner_kind: store::Owner::Snapshot,
                owner_id: "s",
                format: "source_text",
                format_version: 1,
            },
            source,
            None,
            &AtomicBool::new(false),
        )
        .unwrap();
    repo.record_snapshot("p", "s", "source").unwrap();
    let started = core
        .call(
            "start",
            &json!({"projectId":"p","snapshotId":"s","kind":"analyze",
        "context":{"kind":"global"},"selected":["network_objects"]}),
        )
        .unwrap();
    let id = &started["identity"];
    let request =
        json!({"identity":id,"binding":null,"category":"objects","offset":0,"limit":25,"query":""});
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let status = core.call("status", &json!({"identity":id})).unwrap();
        if status["state"] == "finished" {
            break;
        }
        assert!(Instant::now() < until, "synthetic analysis did not finish");
        std::thread::sleep(Duration::from_millis(20));
    }
    let first = core.call("source_rows", &request).unwrap();
    assert_eq!(first["rows"][0]["cells"]["name"], "host");
    let mut wrong_binding = request.clone();
    wrong_binding["binding"] = json!({"sourceSha256":"0".repeat(64),
        "contextKey":first["binding"]["contextKey"],"assessmentDigest":first["binding"]["assessmentDigest"]});
    assert_eq!(
        core.call("source_rows", &wrong_binding).unwrap_err(),
        facade::STALE
    );
    let mut stale = request.clone();
    stale["identity"]["generation"] = json!(2);
    assert_eq!(core.call("source_rows", &stale).unwrap_err(), facade::STALE);
    let result_id: String = db.lock().query_row("SELECT result_artifact_id FROM fw_migration_bootstrap_attempts WHERE project_id='p' AND job_id=?1", [id["jobId"].as_str().unwrap()], |r| r.get(0)).unwrap();
    let inputs_id: String = db.lock().query_row("SELECT analysis_inputs_artifact_id FROM fw_migration_bootstrap_attempts WHERE project_id='p' AND job_id=?1", [id["jobId"].as_str().unwrap()], |r| r.get(0)).unwrap();
    // Fault injection in this disposable fixture only: normal DB triggers forbid metadata edits.
    db.lock()
        .execute_batch("DROP TRIGGER fw_migration_artifact_update")
        .unwrap();
    for artifact_id in ["source", result_id.as_str(), inputs_id.as_str()] {
        let previous: String = db
            .lock()
            .query_row(
                "SELECT plaintext_sha256 FROM fw_migration_artifacts WHERE id=?1",
                [artifact_id],
                |r| r.get(0),
            )
            .unwrap();
        db.lock()
            .execute(
                "UPDATE fw_migration_artifacts SET plaintext_sha256=?2 WHERE id=?1",
                rusqlite::params![artifact_id, "0".repeat(64)],
            )
            .unwrap();
        assert!(core.call("source_rows", &request).is_err());
        db.lock()
            .execute(
                "UPDATE fw_migration_artifacts SET plaintext_sha256=?2 WHERE id=?1",
                rusqlite::params![artifact_id, previous],
            )
            .unwrap();
    }
    vault.lock("synthetic");
    assert_eq!(
        core.call("source_rows", &request).unwrap_err(),
        facade::LOCKED
    );
}
