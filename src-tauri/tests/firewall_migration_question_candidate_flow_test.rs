//! Verification-only synthetic private roundtrip; no production route or target authority.
#![cfg(unix)]
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "This question flow borrows VaultLock without session consumers"
)]
#[path = "../src/vault/lock.rs"]
pub mod existing_lock;
pub mod vault {
    pub use crate::existing_aead as aead;
    pub use crate::existing_lock::VaultLock;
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
#[path = "../src/firewall_migration/files.rs"]
pub mod artifact_files;
#[path = "../src/firewall_migration/service.rs"]
pub mod artifact_service;
#[path = "../src/firewall_migration/store.rs"]
pub mod artifact_store;
#[path = "../src/firewall_migration/bootstrap.rs"]
pub mod bootstrap;
#[path = "../src/firewall_migration/bootstrap_flow.rs"]
pub mod bootstrap_flow;
#[cfg_attr(
    unix,
    expect(unused_imports, reason = "Question flow omits review transport")
)]
#[expect(
    dead_code,
    reason = "Question flow borrows controller without review transport"
)]
#[path = "../src/firewall_migration/controller.rs"]
pub mod controller;
pub mod firewall_migration {
    pub use crate::{
        analysis_body, analysis_protocol, artifact, artifact_files as files,
        artifact_service as service, artifact_store as store, bootstrap, bootstrap_flow,
        controller,
    };
}

use parking_lot::Mutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    os::{fd::OwnedFd, unix::fs::PermissionsExt, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const CAP: usize = 1024 * 1024;
fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(file!())
        .canonicalize()
        .expect("trusted test source path")
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .into()
}
fn runtime() -> PathBuf {
    repo().join("sidecar/.venv/bin/python")
}
fn hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
// Child ownership, not PID discovery: never signal a child after try_wait/wait reaps it.
struct Helper(Option<Child>);
impl Drop for Helper {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
fn exchange(mode: &str, request: &Value, cwd: &Path) -> Zeroizing<Vec<u8>> {
    let bytes = Zeroizing::new(serde_json::to_vec(request).expect("private helper request"));
    assert!(bytes.len() <= CAP, "private helper input cap");
    let end = Instant::now() + Duration::from_secs(15);
    let (mut pipe, child_pipe) = UnixStream::pair().expect("private pipe");
    let mut child = Helper(Some(
        Command::new(runtime())
            .args(["-I", "-B", "-u"])
            .arg(repo().join("sidecar/tests/firewall_migration/question_flow_fixture.py"))
            .arg(mode)
            .env_clear()
            .env("LC_ALL", "C")
            .current_dir(cwd)
            .stdin(Stdio::from(OwnedFd::from(
                child_pipe.try_clone().expect("private pipe"),
            )))
            .stdout(Stdio::from(OwnedFd::from(child_pipe)))
            .stderr(Stdio::null())
            .spawn()
            .expect("private helper start"),
    ));
    // Refresh a single absolute deadline for every bounded I/O operation.
    fn transfer(pipe: &mut UnixStream, bytes: &mut [u8], write: bool, end: Instant) {
        let mut offset = 0;
        while offset < bytes.len() {
            let left = end
                .checked_duration_since(Instant::now())
                .expect("private helper deadline");
            pipe.set_read_timeout(Some(left))
                .expect("private pipe timeout");
            pipe.set_write_timeout(Some(left))
                .expect("private pipe timeout");
            let n = if write {
                pipe.write(&bytes[offset..])
            } else {
                pipe.read(&mut bytes[offset..])
            }
            .expect("private helper exchange");
            assert!(n > 0, "private helper truncated exchange");
            offset += n;
        }
    }
    let mut framed = Zeroizing::new(Vec::with_capacity(bytes.len() + 4));
    framed.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    framed.extend_from_slice(&bytes);
    transfer(&mut pipe, &mut framed, true, end);
    pipe.shutdown(std::net::Shutdown::Write)
        .expect("private pipe close");
    let mut header = [0; 4];
    transfer(&mut pipe, &mut header, false, end);
    let size = u32::from_be_bytes(header) as usize;
    assert!((1..=CAP).contains(&size), "private helper output cap");
    let mut output = Zeroizing::new(vec![0; size]);
    transfer(&mut pipe, &mut output, false, end);
    let left = end
        .checked_duration_since(Instant::now())
        .expect("private helper deadline");
    pipe.set_read_timeout(Some(left))
        .expect("private pipe timeout");
    assert_eq!(pipe.read(&mut [0]).expect("private helper EOF"), 0);
    loop {
        if let Some(status) = child
            .0
            .as_mut()
            .unwrap()
            .try_wait()
            .expect("private helper wait")
        {
            child.0.take(); // Already reaped: disarm before checking status.
            assert!(status.success(), "private helper failed");
            break;
        }
        assert!(Instant::now() < end, "private helper deadline");
        std::thread::sleep(Duration::from_millis(5));
    }
    output
}
struct Fixture {
    root: tempfile::TempDir,
    db: Arc<Mutex<rusqlite::Connection>>,
    meta: artifact_store::Store,
    vault: Arc<vault::VaultLock>,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let c = rusqlite::Connection::open(root.path().join("metadata.sqlite")).unwrap();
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
        c.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES ('fixture','fixture','{}',?1)", [vec![0u8;16]]).unwrap();
        let db = Arc::new(Mutex::new(c));
        let meta = artifact_store::Store::new(db.clone()).unwrap();
        meta.create_project("p", "fixture", 1).unwrap();
        meta.reserve_owner("p", "s", artifact_store::Owner::Snapshot)
            .unwrap();
        let vault = Arc::new(vault::VaultLock::new(Duration::from_secs(120)));
        vault.unlock("fixture", Zeroizing::new([7; 32]), "fixture".into());
        Self {
            root,
            db,
            meta,
            vault,
        }
    }
    fn service(&self) -> artifact_service::Service {
        artifact_service::Service::new(
            self.meta.clone(),
            artifact_files::Store::new(self.root.path().join("protected")).unwrap(),
            self.vault.clone(),
        )
    }
    fn publish(&self, id: &str, format: &str, bytes: &[u8]) {
        self.service()
            .publish(
                &artifact_service::Publication {
                    project_id: "p",
                    artifact_id: id,
                    owner_id: "s",
                    owner_kind: artifact_store::Owner::Snapshot,
                    format,
                    format_version: 1,
                },
                bytes,
                None,
                &AtomicBool::new(false),
            )
            .unwrap();
    }
    fn read(&self, id: &str) -> Zeroizing<Vec<u8>> {
        self.service()
            .read("p", id, &AtomicBool::new(false))
            .unwrap()
    }
    fn analyze(&self, input_id: &str) -> bootstrap_flow::SourceResult {
        let flow = bootstrap_flow::SourceFlow::new(
            self.db.clone(),
            artifact_files::Store::new(self.root.path().join("protected")).unwrap(),
            self.vault.clone(),
            controller::Controller::new(runtime()).unwrap(),
        )
        .unwrap();
        let ticket = flow
            .start_owned(&bootstrap::Start {
                project_id: "p",
                snapshot_id: "s",
                source_artifact_id: "source",
                kind: bootstrap::Kind::Analyze,
                analysis_inputs_artifact_id: Some(input_id),
                parent: Some(bootstrap::Parent {
                    revision_id: None,
                    revision_no: 0,
                }),
            })
            .unwrap();
        assert_eq!(
            ticket.attempt().analysis_inputs_artifact_id.as_deref(),
            Some(input_id)
        );
        let result = flow
            .run_started(
                ticket,
                controller::Timeouts {
                    startup: Duration::from_secs(10),
                    overall: Duration::from_secs(30),
                },
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
        assert_eq!(result.attempt.state, bootstrap::State::Finished);
        assert!(result.cleanup.leader_reaped);
        assert_eq!(result.cleanup.warning(), "FW_BOOTSTRAP_CLEANUP_UNCONFIRMED");
        result
    }
}
fn assert_readonly(v: &Value) {
    match v {
        Value::Object(o) => {
            for (k, v) in o {
                if k == "assessment_only" {
                    assert_eq!(v, true);
                }
                if [
                    "effective_resolved",
                    "absolute_resolved",
                    "execution_admitted",
                    "source_coverage_complete",
                    "target_binding_resolved",
                    "effective_protection_resolved",
                    "target_equivalence_resolved",
                ]
                .contains(&k.as_str())
                {
                    assert_eq!(v, false);
                }
                assert_readonly(v);
            }
        }
        Value::Array(a) => {
            for v in a {
                assert_readonly(v);
            }
        }
        _ => (),
    }
}
fn scan(path: &Path, protected: &Path, blobs: &mut usize) {
    let m = std::fs::symlink_metadata(path).unwrap();
    assert!(!m.file_type().is_symlink());
    if m.is_dir() {
        assert_eq!(m.permissions().mode() & 0o077, 0);
        for entry in std::fs::read_dir(path).unwrap() {
            scan(&entry.unwrap().path(), protected, blobs);
        }
    } else {
        let bytes = std::fs::read(path).unwrap();
        for needle in [
            b"PRIVATE-CONTEXT-CANARY".as_slice(),
            b"\"component_decisions\"",
            b"\"source_assessment\"",
            b"\"source_coverage_complete\"",
        ] {
            assert!(
                !bytes.windows(needle.len()).any(|w| w == needle),
                "private plaintext found"
            );
        }
        if path.starts_with(protected) {
            assert!(bytes.starts_with(b"TFWMIG01"));
            assert_eq!(m.permissions().mode() & 0o077, 0);
            *blobs += 1;
        }
    }
}
#[test]
fn question_candidate_private_protected_roundtrip() {
    println!(
        "QUESTION_FLOW_LOCATOR file={} absolute={}",
        file!(),
        Path::new(file!()).is_absolute()
    );
    let f = Fixture::new();
    let generated = exchange("fixture", &json!({}), f.root.path());
    let fixture: Value = serde_json::from_slice(&generated).expect("synthetic fixture");
    let source = fixture["source"].as_str().unwrap().as_bytes();
    let inputs = Zeroizing::new(serde_json::to_vec(&fixture["inputs"]).unwrap());
    f.publish("source", "source_text", source);
    f.meta.record_snapshot("p", "s", "source").unwrap();
    f.publish("inputs1", "analysis_inputs", &inputs);
    let source_meta = f.meta.artifact("p", "source").unwrap();
    let input_meta = f.meta.artifact("p", "inputs1").unwrap();
    let first = f.analyze("inputs1");
    let baseline_meta = f
        .meta
        .artifact("p", &first.attempt.output_artifact_id)
        .unwrap();
    let original = f.read("source");
    let old_inputs = f.read("inputs1");
    let baseline_bytes = f.read(&first.attempt.output_artifact_id);
    let baseline: Value = serde_json::from_slice(&baseline_bytes).expect("protected baseline");
    assert_eq!(hash(&original), hash(source));
    assert!(
        old_inputs.as_slice() == inputs.as_slice(),
        "old input bytes"
    );
    let q = baseline["questions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["code"] == "directory_product_attestation")
        .unwrap();
    assert_eq!(q["answered"], false);
    assert!(q["choices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == "active_directory"));
    let proposal = json!({"sourceSha256":hash(&original),
        "contextKey":hash(&serde_json::to_vec(&baseline["selected_context"]).unwrap()),
        "assessmentDigest":hash(&baseline_bytes), "questionId":q["id"], "choice":"active_directory"});
    let request = json!({"source":std::str::from_utf8(&original).unwrap(), "body":baseline,
        "inputs":serde_json::from_slice::<Value>(&old_inputs).unwrap(), "proposal":proposal});
    let candidate = exchange("candidate", &request, f.root.path());
    let new_inputs: Value = serde_json::from_slice(&candidate).expect("canonical candidate");
    assert!(
        serde_json::to_vec(&new_inputs).unwrap() == candidate.as_slice(),
        "canonical bytes"
    );
    f.publish("inputs2", "analysis_inputs", &candidate);
    let candidate_meta = f.meta.artifact("p", "inputs2").unwrap();
    assert_eq!(candidate_meta.owner_id, "s");
    assert_eq!(candidate_meta.owner_kind, "snapshot");
    let second = f.analyze("inputs2");
    assert!(
        f.meta.artifact("p", "source").unwrap() == source_meta,
        "source metadata unchanged"
    );
    assert!(
        f.meta.artifact("p", "inputs1").unwrap() == input_meta,
        "input metadata unchanged"
    );
    assert!(
        f.meta
            .artifact("p", &first.attempt.output_artifact_id)
            .unwrap()
            == baseline_meta,
        "baseline metadata unchanged"
    );
    assert_ne!(first.attempt.job_id, second.attempt.job_id);
    assert_ne!(
        first.attempt.output_artifact_id,
        second.attempt.output_artifact_id
    );
    assert_eq!(first.attempt.source_sha256, second.attempt.source_sha256);
    let updated_bytes = f.read(&second.attempt.output_artifact_id);
    let updated: Value = serde_json::from_slice(&updated_bytes).expect("protected reassessment");
    assert_eq!(updated["source_sha256"], hash(&original));
    for key in [
        "source_metadata",
        "source_byte_length",
        "source_line_count",
        "selected_context",
        "scope",
    ] {
        assert!(baseline[key] == updated[key], "immutable source metadata");
    }
    assert!(updated["questions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == q["id"] && item["answered"] == true));
    assert_readonly(&baseline);
    assert_readonly(&updated);
    assert_eq!(updated["assessment_only"], true);
    assert_eq!(updated["source_coverage_complete"], false);
    assert_eq!(updated["execution_admitted"], false);
    let requirements = updated["requirements"].as_array().unwrap();
    assert!(!requirements.is_empty());
    assert!(requirements.iter().all(|r| r["resolved"] == false));
    for code in [
        "ad_realm_exact_directory_target_group_user_ids_not_display_names",
        "supported_user_ip_architecture_trust_reachability_cert_version_license",
        "correct_wrong_unknown_stale_identity_enforcement_evidence",
    ] {
        assert!(
            requirements
                .iter()
                .any(|r| r["code"] == code && r["resolved"] == false),
            "AD/runtime remains unverified"
        );
    }
    assert!(
        f.read("source").as_slice() == original.as_slice(),
        "original unchanged"
    );
    assert!(
        f.read("inputs1").as_slice() == old_inputs.as_slice(),
        "old input unchanged"
    );
    assert!(
        f.read("inputs2").as_slice() == candidate.as_slice(),
        "new input readback"
    );
    assert!(
        f.read(&first.attempt.output_artifact_id).as_slice() == baseline_bytes.as_slice(),
        "baseline unchanged"
    );
    let mut blobs = 0;
    scan(f.root.path(), &f.root.path().join("protected"), &mut blobs);
    assert_eq!(blobs, 5);
    println!("QUESTION_FLOW_PROOF new_cases=1 protected_blobs=5 source_sha256={} candidate_sha256={} body_sha256={} cleanup=unconfirmed", hash(&original), hash(&candidate), hash(&updated_bytes));
}
