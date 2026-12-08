//! Synthetic broker admission and encrypted reply checks; no application profile access.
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
use serde_json::{json, Value};
#[test]
fn unattested_native_package_cannot_advertise_or_admit_a_chooser() {
    assert!(!facade::native_ready(false));
    assert_eq!(facade::native_ready(true), cfg!(unix));
}
#[cfg(unix)]
struct Fixture {
    _dir: tempfile::TempDir,
    core: facade::Core,
    db: std::sync::Arc<parking_lot::Mutex<rusqlite::Connection>>,
    vault: std::sync::Arc<vault::VaultLock>,
}
#[cfg(unix)]
impl Fixture {
    fn new() -> Self {
        Self::with_source(b"config firewall address\n edit SYNTHETIC_SENTINEL\n set subnet 192.0.2.1 255.255.255.255\n next\nend\n")
    }
    fn with_source(source: &[u8]) -> Self {
        Self::with_source_timeout(source, std::time::Duration::from_secs(600))
    }
    fn with_source_timeout(source: &[u8], idle: std::time::Duration) -> Self {
        Self::with_profile(source, idle, 0o700)
    }
    fn with_profile(source: &[u8], idle: std::time::Duration, mode: u32) -> Self {
        use std::{
            os::unix::fs::PermissionsExt,
            sync::{atomic::AtomicBool, Arc},
        };
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(mode))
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
        c.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES ('synthetic','synthetic','{}',?1)",[vec![0u8;16]]).unwrap();
        let db = Arc::new(parking_lot::Mutex::new(c));
        let vault = Arc::new(vault::VaultLock::new(idle));
        vault.unlock(
            "synthetic",
            zeroize::Zeroizing::new([7; 32]),
            "synthetic".into(),
        );
        let python = std::path::PathBuf::from(file!())
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("sidecar/.venv/bin/python");
        let core = facade::Core::new_attested(db.clone(), vault.clone(), python).unwrap();
        let repo = store::Store::new(db.clone()).unwrap();
        repo.create_project("p", "synthetic", 1).unwrap();
        repo.reserve_owner("p", "s", store::Owner::Snapshot)
            .unwrap();
        let svc = service::Service::new(
            repo.clone(),
            files::Store::new(dir.path().join("firewall-migration/artifacts")).unwrap(),
            vault.clone(),
        );
        svc.publish(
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
        Self {
            _dir: dir,
            core,
            db,
            vault,
        }
    }
}
#[cfg(unix)]
#[test]
fn owned_source_discovery_runs_and_projects_only_safe_view() {
    let f = Fixture::new();
    let started = f
        .core
        .call(
            "start",
            &json!({"projectId":"p","snapshotId":"s","kind":"discover"}),
        )
        .unwrap();
    let id = started["identity"].clone();
    assert_eq!(id["projectId"], "p");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let status = f.core.call("status", &json!({"identity":id})).unwrap();
        if status["state"] == "finished" {
            break;
        }
        assert!(
            std::time::Instant::now() < until,
            "discovery did not finish: {status}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let view = f.core.call("review", &json!({"identity":id})).unwrap();
    assert_eq!(view["kind"], "discovery");
    assert_eq!(view["view"]["requiresContextBinding"], true);
    assert!(!view.to_string().contains("SYNTHETIC_SENTINEL"));
}
#[cfg(unix)]
fn wait_finished(f: &Fixture, id: &Value) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let status = f.core.call("status", &json!({"identity":id})).unwrap();
        if status["state"] == "finished" {
            return;
        }
        assert!(
            status["state"] == "running" || status["state"] == "publishing",
            "unexpected terminal {status}"
        );
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
#[cfg(unix)]
#[test]
fn analyzed_protected_inputs_and_assessment_return_canonical_binding_only() {
    let f=Fixture::with_source(b"config global\n config firewall address\n edit SYNTHETIC_SENTINEL\n set subnet 192.0.2.1 255.255.255.255\n next\n end\nend\n");
    let job=f.core.call("start",&json!({"projectId":"p","snapshotId":"s","kind":"analyze","context":{"kind":"global"},"bindUnwrapped":true,"selected":["network_objects"]})).unwrap();
    wait_finished(&f, &job["identity"]);
    let view = f.core.call("review", &job).unwrap();
    assert_eq!(view["kind"], "assessment");
    assert_eq!(
        view["view"]["assessmentView"]["selected"],
        json!(["network_objects"])
    );
    assert_eq!(
        view["view"]["questionsView"]["binding"]["assessmentDigest"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert!(view["view"].get("requirementsView").is_some());
    assert!(!view.to_string().contains("rootSource"));
    assert!(!view.to_string().contains("component_decisions"));
}
#[cfg(unix)]
#[test]
fn reassessment_uses_exact_baseline_and_stale_requests_create_nothing() {
    let f=Fixture::with_source(b"config global\n config firewall address\n edit SYNTHETIC_SENTINEL\n set subnet 192.0.2.1 255.255.255.255\n next\n end\nend\n");
    let job=f.core.call("start",&json!({"projectId":"p","snapshotId":"s","kind":"analyze","context":{"kind":"global"},"selected":["network_objects"]})).unwrap();
    wait_finished(&f, &job["identity"]);
    let view = f.core.call("review", &job).unwrap();
    let binding = view["view"]["questionsView"]["binding"].clone();
    let next = f
        .core
        .call(
            "reassess",
            &json!({"identity":job["identity"],"baselineBinding":binding,"selected":[]}),
        )
        .unwrap();
    wait_finished(&f, &next["identity"]);
    let count = || {
        f.db.lock()
            .query_row("SELECT count(*) FROM fw_migration_artifacts", [], |r| {
                r.get::<_, u64>(0)
            })
            .unwrap()
    };
    let before = count();
    assert_eq!(f.core.call("reassess",&json!({"identity":job["identity"],"baselineBinding":binding,"selected":["network_objects"]})).unwrap_err(),facade::STALE);
    assert_eq!(before, count());
    let final_view = f.core.call("review", &next).unwrap();
    assert_eq!(final_view["view"]["assessmentView"]["selected"], json!([]));
}
#[cfg(unix)]
#[test]
fn project_list_contains_owned_metadata_only_and_locked_wrong_vault_cannot_start() {
    let f = Fixture::new();
    let list = f.core.call("list_projects", &json!({})).unwrap();
    assert_eq!(list["projects"][0]["projectId"], "p");
    assert_eq!(list["projects"][0]["snapshotId"], "s");
    assert!(!list.to_string().contains("SYNTHETIC_SENTINEL"));
    assert!(!list.to_string().contains("source_text"));
    f.vault.lock("synthetic");
    f.vault
        .unlock("other", zeroize::Zeroizing::new([9; 32]), "other".into());
    assert_eq!(
        f.core
            .call(
                "start",
                &json!({"projectId":"p","snapshotId":"s","kind":"discover"})
            )
            .unwrap_err(),
        facade::LOCKED
    );
    assert_eq!(
        f.core
            .call(
                "unlock",
                &json!({"name":"SYNTHETIC","passphrase":"SYNTHETIC"})
            )
            .unwrap_err(),
        "FW_MIGRATION_USE_VAULT_SETTINGS"
    );
}
#[test]
fn encoded_size_and_unknown_fields_are_rejected_before_payload_clone() {
    let mut body = request();
    body["operation"] = json!("unlock");
    body["payload"] = json!({"name":"synthetic","passphrase":"\u{0001}".repeat(200000)});
    assert!(facade::admit(&policy(), "main", Some("tauri://localhost"), &body).is_err());
}
#[cfg(unix)]
#[test]
fn helper_failure_and_wrong_snapshot_publish_no_inputs_or_jobs() {
    let f = Fixture::new();
    let count = || {
        f.db.lock()
            .query_row("SELECT count(*) FROM fw_migration_artifacts", [], |r| {
                r.get::<_, u64>(0)
            })
            .unwrap()
    };
    let before = count();
    assert!(f
        .core
        .call(
            "start",
            &json!({"projectId":"p","snapshotId":"other","kind":"discover"})
        )
        .is_err());
    assert!(f.core.call("start",&json!({"projectId":"p","snapshotId":"s","kind":"analyze","context":{"kind":"vdom","vdom":"not-present"},"selected":[]})).is_err());
    assert_eq!(before, count());
    assert_eq!(
        f.db.lock()
            .query_row(
                "SELECT count(*) FROM fw_migration_bootstrap_attempts",
                [],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        0
    );
}
#[cfg(unix)]
#[test]
fn busy_and_wrong_generation_do_not_publish_or_cancel_new_work() {
    let f = Fixture::new();
    let job = f
        .core
        .call(
            "start",
            &json!({"projectId":"p","snapshotId":"s","kind":"discover"}),
        )
        .unwrap();
    let before =
        f.db.lock()
            .query_row(
                "SELECT count(*) FROM fw_migration_artifacts WHERE format='analysis_inputs'",
                [],
                |r| r.get::<_, u64>(0),
            )
            .unwrap();
    assert_eq!(f.core.call("start",&json!({"projectId":"p","snapshotId":"s","kind":"analyze","context":{"kind":"global"},"bindUnwrapped":true})).unwrap_err(),facade::BUSY);
    let mut bad = job.clone();
    bad["identity"]["generation"] = json!(2);
    assert_eq!(f.core.call("cancel", &bad).unwrap_err(), facade::STALE);
    assert_eq!(
        f.db.lock()
            .query_row(
                "SELECT count(*) FROM fw_migration_artifacts WHERE format='analysis_inputs'",
                [],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        before
    );
    wait_finished(&f, &job["identity"]);
    let cancel = f.core.call("cancel", &job).unwrap();
    assert_eq!(cancel["cancellationRequested"], false);
}
#[cfg(unix)]
#[test]
fn native_dismissal_and_locked_import_do_not_create_rows() {
    let f = Fixture::new();
    let before =
        f.db.lock()
            .query_row("SELECT count(*) FROM fw_migration_projects", [], |r| {
                r.get::<_, u64>(0)
            })
            .unwrap();
    assert_eq!(
        f.core.import_native_selection("synthetic", None).unwrap(),
        json!({"dismissed":true})
    );
    f.vault.lock("synthetic");
    assert_eq!(
        f.core
            .import_native_selection(
                "synthetic",
                Some(intake::SelectedSource::from_native_selection(
                    f._dir.path().join("synthetic-missing-file")
                ))
            )
            .unwrap_err(),
        facade::LOCKED
    );
    assert_eq!(
        f.db.lock()
            .query_row("SELECT count(*) FROM fw_migration_projects", [], |r| r
                .get::<_, u64>(0))
            .unwrap(),
        before
    );
}
#[cfg(unix)]
#[test]
fn answer_candidates_are_helper_bound_and_null_proposals_publish_nothing() {
    for (source,bind) in [
        (&b"config vdom\n edit synthetic\n config system settings\n end\n config user ldap\n edit directory\n set server 192.0.2.1\n set cnid sAMAccountName\n set dn example\n next\n end\n next\nend\n"[..],false),
        (&b"config system settings\n end\n config user ldap\n edit directory\n set server 192.0.2.1\n set cnid sAMAccountName\n set dn example\n next\n end\n"[..],true),
    ] {
    let f=Fixture::with_source(source);
    let job=f.core.call("start",&json!({"projectId":"p","snapshotId":"s","kind":"analyze","context":{"kind":"vdom","vdom":"synthetic"},"bindUnwrapped":bind,"selected":["identity"]})).unwrap();
    wait_finished(&f, &job["identity"]);
    let view = f.core.call("review", &job).unwrap();
    let questions = &view["view"]["questionsView"];
    let binding = questions["binding"].clone();
    let question = questions["questions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["kind"] == "enum-choice" && !q["choices"].as_array().unwrap().is_empty())
        .expect("synthetic enum question");
    let mut proposal = binding.clone();
    proposal["questionId"] = question["id"].clone();
    proposal["choice"] = Value::Null;
    let count = || {
        f.db.lock()
            .query_row("SELECT count(*) FROM fw_migration_artifacts", [], |r| {
                r.get::<_, u64>(0)
            })
            .unwrap()
    };
    let before = count();
    assert!(f.core.call("reassess",&json!({"identity":job["identity"],"baselineBinding":binding,"answerProposals":[proposal]})).is_err());
    assert_eq!(before, count());
    proposal["choice"] = question["choices"][0].clone();
    let next=f.core.call("reassess",&json!({"identity":job["identity"],"baselineBinding":binding,"answerProposals":[proposal]})).unwrap();
    wait_finished(&f, &next["identity"]);
    let result = f.core.call("review", &next).unwrap();
    assert!(result["view"]["questionsView"]["questions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|q| q["id"] == question["id"] && q["answered"] == true));
    }
}
#[test]
fn path_shaped_ids_and_extra_context_fields_fail_before_core_initialization() {
    for payload in [
        json!({"projectId":"../synthetic","snapshotId":"s","kind":"discover"}),
        json!({"projectId":"p","snapshotId":"s","kind":"analyze","context":{"kind":"global","path":"SYNTHETIC"}}),
    ] {
        let mut body = request();
        body["operation"] = json!("start");
        body["payload"] = payload;
        assert!(facade::admit(&policy(), "main", Some("tauri://localhost"), &body).is_err());
    }
}
#[cfg(unix)]
#[test]
fn synthetic_native_import_returns_receipt_without_automatic_discovery_or_path() {
    let f = Fixture::new();
    let path = f._dir.path().join("SYNTHETIC_FILENAME_NOT_METADATA.conf");
    std::fs::write(&path, b"synthetic unknown source\n").unwrap();
    let receipt = f
        .core
        .import_native_selection(
            "synthetic",
            Some(intake::SelectedSource::from_native_selection(path)),
        )
        .unwrap();
    assert_eq!(receipt["dismissed"], false);
    assert_eq!(receipt["sourceByteLength"], 25);
    assert_eq!(receipt["sourceSha256"].as_str().unwrap().len(), 64);
    assert!(!receipt.to_string().contains("FILENAME"));
    assert_eq!(
        f.db.lock()
            .query_row(
                "SELECT count(*) FROM fw_migration_bootstrap_attempts",
                [],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        0
    );
}
#[cfg(unix)]
#[test]
fn sparse_oversized_native_selection_creates_no_project() {
    let f = Fixture::new();
    let path = f._dir.path().join("synthetic-sparse");
    std::fs::File::create(&path)
        .unwrap()
        .set_len(268435413)
        .unwrap();
    let count = || {
        f.db.lock()
            .query_row("SELECT count(*) FROM fw_migration_projects", [], |r| {
                r.get::<_, u64>(0)
            })
            .unwrap()
    };
    let before = count();
    assert_eq!(
        f.core
            .import_native_selection(
                "synthetic",
                Some(intake::SelectedSource::from_native_selection(path))
            )
            .unwrap_err(),
        "FW_MIGRATION_SOURCE_TOO_LARGE"
    );
    assert_eq!(before, count());
}
#[cfg(unix)]
#[test]
fn persisted_restart_is_observational_and_never_adopts_or_autoruns() {
    let f = Fixture::new();
    let attempt = bootstrap::Store::new(f.db.clone())
        .unwrap()
        .start_bootstrap(&bootstrap::Start {
            project_id: "p",
            snapshot_id: "s",
            source_artifact_id: "source",
            kind: bootstrap::Kind::Discover,
            analysis_inputs_artifact_id: None,
            parent: None,
        })
        .unwrap();
    let Fixture {
        _dir,
        core,
        db,
        vault,
    } = f;
    core.shutdown();
    drop(core);
    let python = std::path::PathBuf::from(file!())
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("sidecar/.venv/bin/python");
    let reopened = facade::Core::new_attested(db.clone(), vault, python).unwrap();
    let payload = json!({"identity":{"projectId":"p","jobId":attempt.job_id,"attempt":attempt.attempt,"generation":attempt.generation}});
    let status = reopened.call("status", &payload).unwrap();
    assert_eq!(status["state"], "running");
    assert_eq!(status["owned"], false);
    assert_eq!(status["resultAvailable"], false);
    assert_eq!(
        reopened.call("cancel", &payload).unwrap()["cancellationRequested"],
        false
    );
    assert_eq!(
        db.lock()
            .query_row(
                "SELECT count(*) FROM fw_migration_bootstrap_attempts",
                [],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        1
    );
    drop(reopened);
    drop(_dir);
}
#[cfg(unix)]
#[test]
fn status_polling_does_not_extend_shared_vault_idle_unlock() {
    let f =
        Fixture::with_source_timeout(b"config global\nend\n", std::time::Duration::from_secs(1));
    let a = bootstrap::Store::new(f.db.clone())
        .unwrap()
        .start_bootstrap(&bootstrap::Start {
            project_id: "p",
            snapshot_id: "s",
            source_artifact_id: "source",
            kind: bootstrap::Kind::Discover,
            analysis_inputs_artifact_id: None,
            parent: None,
        })
        .unwrap();
    let payload = json!({"identity":{"projectId":"p","jobId":a.job_id,"attempt":a.attempt,"generation":a.generation}});
    let mut status = Value::Null;
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        status = f.core.call("status", &payload).unwrap();
    }
    assert_eq!(status["vaultUnlocked"], false);
}
#[cfg(unix)]
#[test]
fn private_feature_root_does_not_require_chmod_of_existing_profile_parent() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::with_profile(
        b"config global\nend\n",
        std::time::Duration::from_secs(600),
        0o755,
    );
    assert_eq!(
        std::fs::metadata(f._dir.path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(
        std::fs::metadata(f._dir.path().join("firewall-migration"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
}
#[cfg(unix)]
#[test]
fn exact_unwrapped_global_source_prepares_analyzes_reviews_and_reassesses() {
    let f = Fixture::new();
    let job=f.core.call("start",&json!({"projectId":"p","snapshotId":"s","kind":"analyze","context":{"kind":"global"},"bindUnwrapped":true,"selected":["network_objects"]})).unwrap();
    wait_finished(&f, &job["identity"]);
    let view = f.core.call("review", &job).unwrap();
    assert_eq!(
        view["view"]["assessmentView"]["selected"],
        json!(["network_objects"])
    );
    let next=f.core.call("reassess",&json!({"identity":job["identity"],"baselineBinding":view["view"]["questionsView"]["binding"],"selected":["network_objects","service_objects"]})).unwrap();
    wait_finished(&f, &next["identity"]);
    assert_eq!(
        f.core.call("review", &next).unwrap()["view"]["assessmentView"]["selected"],
        json!(["network_objects", "service_objects"])
    );
}
#[cfg(unix)]
#[test]
fn unowned_persisted_attempt_requires_reconciliation_without_changing_any_evidence() {
    let f = Fixture::new();
    bootstrap::Store::new(f.db.clone())
        .unwrap()
        .start_bootstrap(&bootstrap::Start {
            project_id: "p",
            snapshot_id: "s",
            source_artifact_id: "source",
            kind: bootstrap::Kind::Discover,
            analysis_inputs_artifact_id: None,
            parent: None,
        })
        .unwrap();
    let Fixture {
        _dir,
        core,
        db,
        vault,
    } = f;
    core.shutdown();
    drop(core);
    let snapshot = || {
        let c = db.lock();
        [
            "SELECT * FROM fw_migration_bootstrap_attempts ORDER BY rowid",
            "SELECT * FROM fw_migration_history ORDER BY rowid",
            "SELECT * FROM fw_migration_artifacts ORDER BY rowid",
        ]
        .iter()
        .map(|sql| {
            let mut s = c.prepare(sql).unwrap();
            let n = s.column_count();
            let rows = s
                .query_map([], |row| {
                    (0..n)
                        .map(|i| row.get::<_, rusqlite::types::Value>(i))
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
                .unwrap();
            rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
        })
        .collect::<Vec<_>>()
    };
    let before = snapshot();
    let python = std::path::PathBuf::from(file!())
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("sidecar/.venv/bin/python");
    // Concurrent synthetic process forks can briefly retain a CLOEXEC lease until exec.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let reopened = loop {
        match facade::Core::new_attested(db.clone(), vault.clone(), python.clone()) {
            Ok(core) => break core,
            Err(facade::BUSY) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            Err(code) => panic!("synthetic reopen failed: {code}"),
        }
    };
    assert_eq!(
        reopened
            .call(
                "start",
                &json!({"projectId":"p","snapshotId":"s","kind":"discover"})
            )
            .unwrap_err(),
        "FW_MIGRATION_RECONCILIATION_REQUIRED"
    );
    assert_eq!(before, snapshot());
    drop(reopened);
    drop(_dir);
}
fn request() -> Value {
    json!({"version":1,"requestId":"000102030405060708090a0b0c0d0e0f","replyKey":vec![7;32],"operation":"capabilities","payload":{}})
}
fn policy() -> access::CallerPolicy {
    access::CallerPolicy::production(access::AssetOrigin::Tauri)
}
#[test]
fn rejects_path_payload_before_dispatch() {
    let mut body = request();
    body["payload"] = json!({"path":"SYNTHETIC_PRIVATE_PATH"});
    assert!(facade::admit(&policy(), "main", Some("tauri://localhost"), &body).is_err());
}
#[test]
fn denied_caller_never_admits() {
    assert!(facade::admit(
        &policy(),
        "remote",
        Some("https://example.invalid"),
        &request()
    )
    .is_err());
}
fn open_reply(value: Value) -> Value {
    use aes_gcm::{
        aead::{Aead, Payload},
        Aes256Gcm, KeyInit, Nonce,
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    let binding =
        response::ResponseBinding::new("capabilities", "000102030405060708090a0b0c0d0e0f").unwrap();
    let plain = Aes256Gcm::new_from_slice(&[7; 32])
        .unwrap()
        .decrypt(
            Nonce::from_slice(&STANDARD.decode(value["nonce"].as_str().unwrap()).unwrap()),
            Payload {
                msg: &STANDARD
                    .decode(value["ciphertext"].as_str().unwrap())
                    .unwrap(),
                aad: response::test_aad(&binding),
            },
        )
        .unwrap();
    serde_json::from_slice(&plain).unwrap()
}
#[test]
fn oversized_reply_is_sealed_preview_unavailable_not_plaintext_failure() {
    let body = request();
    let p = policy();
    let admitted = facade::admit(&p, "main", Some("tauri://localhost"), &body).unwrap();
    let reply = admitted
        .finish(Ok(json!({"view":"x".repeat(4*1024*1024)})))
        .unwrap();
    let public = serde_json::to_value(reply).unwrap();
    assert!(!public
        .to_string()
        .contains("FW_MIGRATION_PREVIEW_UNAVAILABLE"));
    assert_eq!(
        open_reply(public)["error"]["code"],
        "FW_MIGRATION_PREVIEW_UNAVAILABLE"
    );
}
#[test]
fn void_success_has_own_null_and_business_failure_is_encrypted() {
    for result in [Ok(Value::Null), Err("FW_MIGRATION_LOCKED")] {
        let body = request();
        let p = policy();
        let admitted = facade::admit(&p, "main", Some("tauri://localhost"), &body).unwrap();
        let public = serde_json::to_value(admitted.finish(result).unwrap()).unwrap();
        assert!(!public.to_string().contains("FW_MIGRATION_LOCKED"));
        let inner = open_reply(public);
        if inner["ok"] == true {
            assert!(inner.as_object().unwrap().contains_key("data"));
            assert!(inner["data"].is_null());
        } else {
            assert_eq!(inner["error"], json!({"code":"FW_MIGRATION_LOCKED"}));
        }
    }
}
