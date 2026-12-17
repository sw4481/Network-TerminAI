//! Synthetic installed-worker composition; no application database, GUI or target authority.
#![cfg(unix)]
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
#[expect(
    dead_code,
    reason = "This isolated flow borrows VaultLock without session consumers"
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
    expect(unused_imports, reason = "This flow does not borrow review transport")
)]
#[expect(
    dead_code,
    reason = "This flow borrows controller without review transport consumers"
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

use artifact_service::{Publication, Service};
use artifact_store::Owner;
use bootstrap::{Kind, Start, State};
use parking_lot::Mutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};
use zeroize::Zeroizing;

// Deliberately synthetic operands. Never write this source or decoded results to a file.
const SOURCE: &[u8] = br#"#config-version=FGT-7.6.4-FW-build3596-250627:opmode=0:vdom=1:user=admin
config vdom
edit blue
config firewall address
edit FLOW_V3_CONFIG_SENTINEL
set type ipmask
set subnet 192.0.2.1 255.255.255.255
next
end
config system settings
set central-nat disable
set ngfw-mode profile-based
end
config firewall vip
edit FLOW_V3_VIP_SENTINEL
set type static-nat
set extip 192.0.2.10
set mappedip 10.0.0.10
set extintf FLOW_V3_PORT_SENTINEL
set portforward enable
set protocol tcp
set extport 443
set mappedport 8443
next
end
config user ldap
edit FLOW_V3_LDAP_SENTINEL
set type regular
set group-member-check group-object
set server FLOW_V3_ENDPOINT_SENTINEL
set cnid sAMAccountName
set dn FLOW_V3_DN_SENTINEL
next
end
config user group
edit FLOW_V3_GROUP_SENTINEL
set group-type firewall
set member FLOW_V3_LDAP_SENTINEL
next
end
config antivirus profile
edit FLOW_V3_AV_SENTINEL
set feature-set flow
next
end
config firewall profile-group
edit FLOW_V3_PROFILE_SENTINEL
set av-profile FLOW_V3_AV_SENTINEL
next
end
config firewall policy
edit FLOW_V3_POLICY_SENTINEL
set action accept
set status enable
set groups FLOW_V3_GROUP_SENTINEL
set utm-status enable
set inspection-mode flow
set profile-type group
set profile-group FLOW_V3_PROFILE_SENTINEL
next
end
next
end
"#;
const COMPONENTS: [&str; 9] = [
    "ipv4_addresses",
    "ipv6_addresses",
    "protocol_services",
    "schedules",
    "networking",
    "policies",
    "nat",
    "identity",
    "inspection",
];
fn runtime() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("sidecar/.venv/bin/python")
}
fn inputs() -> Value {
    let decisions: serde_json::Map<String, Value> = COMPONENTS
        .iter()
        .map(|name| ((*name).into(), Value::Null))
        .collect();
    json!({"version":3,"kind":"analysis_inputs","source_sha256":hex::encode(Sha256::digest(SOURCE)),
        "selected_context":{"kind":"vdom","vdom":"blue"},
        "scope":{"version":1,"kind":"scope","selected":["network_objects","service_objects","interfaces_zones","static_routes","access_policies","nat","identity","inspection"],"approved_dependencies":[],"excluded":[]},
        "component_decisions":decisions})
}
fn start() -> Start<'static> {
    Start {
        project_id: "p",
        snapshot_id: "s",
        source_artifact_id: "source",
        kind: Kind::Analyze,
        analysis_inputs_artifact_id: Some("inputs"),
        parent: Some(bootstrap::Parent {
            revision_id: None,
            revision_no: 0,
        }),
    }
}
struct Fixture {
    root: tempfile::TempDir,
    db: Arc<Mutex<rusqlite::Connection>>,
    meta: artifact_store::Store,
    boot: bootstrap::Store,
    vault: Arc<vault::VaultLock>,
}
impl Fixture {
    fn new(input: &Value) -> Self {
        use std::os::unix::fs::PermissionsExt;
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
        meta.reserve_owner("p", "s", Owner::Snapshot).unwrap();
        let boot = bootstrap::Store::new(db.clone()).unwrap();
        let vault = Arc::new(vault::VaultLock::new(Duration::from_secs(120)));
        vault.unlock("fixture", Zeroizing::new([7; 32]), "fixture".into());
        let f = Self {
            root,
            db,
            meta,
            boot,
            vault,
        };
        f.publish("source", "source_text", SOURCE);
        f.meta.record_snapshot("p", "s", "source").unwrap();
        f.publish(
            "inputs",
            "analysis_inputs",
            &serde_json::to_vec(input).unwrap(),
        );
        f
    }
    fn service(&self) -> Service {
        Service::new(
            self.meta.clone(),
            artifact_files::Store::new(self.root.path().join("protected")).unwrap(),
            self.vault.clone(),
        )
    }
    fn publish(&self, id: &str, format: &str, bytes: &[u8]) {
        self.service()
            .publish(
                &Publication {
                    project_id: "p",
                    artifact_id: id,
                    owner_id: "s",
                    owner_kind: Owner::Snapshot,
                    format,
                    format_version: 1,
                },
                bytes,
                None,
                &AtomicBool::new(false),
            )
            .unwrap();
    }
    fn flow(&self) -> bootstrap_flow::SourceFlow {
        bootstrap_flow::SourceFlow::new(
            self.db.clone(),
            artifact_files::Store::new(self.root.path().join("protected")).unwrap(),
            self.vault.clone(),
            controller::Controller::new(runtime()).unwrap(),
        )
        .unwrap()
    }
    fn read(&self, id: &str) -> Zeroizing<Vec<u8>> {
        self.service()
            .read("p", id, &AtomicBool::new(false))
            .unwrap()
    }
    fn assert_private_ciphertext(&self, expected: usize) {
        use std::os::unix::fs::PermissionsExt;
        fn scan(p: &Path, protected: &Path, blobs: &mut usize) {
            if p.is_dir() {
                assert_eq!(
                    std::fs::metadata(p).unwrap().permissions().mode() & 0o077,
                    0
                );
                for e in std::fs::read_dir(p).unwrap() {
                    scan(&e.unwrap().path(), protected, blobs);
                }
            } else {
                let b = std::fs::read(p).unwrap();
                for sentinel in [
                    b"FLOW_V3_".as_slice(),
                    b"\"component_decisions\"",
                    b"\"source_assessment\"",
                    b"\"source_coverage_complete\"",
                ] {
                    assert!(!b.windows(sentinel.len()).any(|w| w == sentinel));
                }
                if p.starts_with(protected) {
                    assert!(b.starts_with(b"TFWMIG01"));
                    assert_eq!(
                        std::fs::metadata(p).unwrap().permissions().mode() & 0o077,
                        0
                    );
                    *blobs += 1;
                }
            }
        }
        let mut blobs = 0;
        scan(
            self.root.path(),
            &self.root.path().join("protected"),
            &mut blobs,
        );
        assert_eq!(blobs, expected);
    }
}
fn limits() -> controller::Timeouts {
    controller::Timeouts {
        startup: Duration::from_secs(10),
        overall: Duration::from_secs(30),
    }
}
fn assert_read_only(v: &Value) {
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
                    "target_binding_resolved",
                    "effective_protection_resolved",
                    "target_equivalence_resolved",
                ]
                .contains(&k.as_str())
                {
                    assert_eq!(v, false, "{k}");
                }
                assert_read_only(v);
            }
        }
        Value::Array(a) => {
            for v in a {
                assert_read_only(v);
            }
        }
        _ => (),
    }
}
#[test]
fn actual_installed_v3_worker_finishes_only_owned_encrypted_readback() {
    let input = inputs();
    let f = Fixture::new(&input);
    let flow = f.flow();
    let ticket = flow.start_owned(&start()).unwrap();
    let owned = ticket.attempt().clone();
    assert_eq!(owned.attempt, 1);
    assert_eq!(owned.generation, 1);
    assert_eq!(owned.parent_revision_id, None);
    assert_eq!(owned.expected_revision_no, Some(0));
    let result = flow
        .run_started(ticket, limits(), Arc::new(AtomicBool::new(false)))
        .unwrap();
    let a = &result.attempt;
    assert_eq!(a.project_id, "p");
    assert_eq!(a.snapshot_id, "s");
    assert_eq!(a.source_artifact_id, "source");
    assert_eq!(a.source_sha256, hex::encode(Sha256::digest(SOURCE)));
    assert_eq!(a.source_bytes, SOURCE.len() as u64);
    assert_eq!(a.analysis_inputs_artifact_id.as_deref(), Some("inputs"));
    assert_eq!(a.job_id, owned.job_id);
    assert_eq!(a.attempt, owned.attempt);
    assert_eq!(a.generation, owned.generation);
    assert_eq!(a.process_token, owned.process_token);
    assert_eq!(a.output_slot_id, owned.output_slot_id);
    assert_eq!(a.output_artifact_id, owned.output_artifact_id);
    assert_eq!(a.state, State::Finished);
    assert_eq!(a.last_sequence, 2);
    assert_eq!(
        a.result_artifact_id.as_deref(),
        Some(a.output_artifact_id.as_str())
    );
    assert_eq!(f.boot.get("p", &a.job_id).unwrap(), *a);
    let slot = f.boot.output("p", &a.job_id, a.attempt).unwrap();
    assert_eq!(slot.slot_id, owned.output_slot_id);
    assert_eq!(slot.artifact_id, result.artifact.artifact_id);
    assert_eq!(slot.format, "source_assessment");
    assert_eq!(slot.plaintext_sha256, result.artifact.sha256);
    let m = f.meta.artifact("p", &a.output_artifact_id).unwrap();
    assert_eq!(m.project_id, "p");
    assert_eq!(m.envelope_id, "fixture");
    assert_eq!(m.key_version, 1);
    assert_eq!(m.plaintext_sha256, result.artifact.sha256);
    assert_eq!(m.plaintext_bytes, result.artifact.byte_length);
    assert_eq!(slot.plaintext_bytes, result.artifact.byte_length);
    assert_eq!(m.format, "source_assessment");
    assert_eq!(m.format_version, 1); // Container version, NOT semantic body version.
    assert_eq!(m.owner_kind, "snapshot");
    assert_eq!(m.owner_id, "s");
    assert_eq!(m.state, "finished");
    let bytes = f.read(&a.output_artifact_id);
    assert_eq!(hex::encode(Sha256::digest(&bytes)), result.artifact.sha256);
    assert_eq!(bytes.len() as u64, result.artifact.byte_length);
    assert_eq!(
        a.result_sha256.as_deref(),
        Some(result.artifact.sha256.as_str())
    );
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["version"], 3);
    assert_eq!(body["kind"], "source_assessment");
    let mut keys: Vec<_> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    let mut expected = vec![
        "version",
        "kind",
        "source_sha256",
        "source_byte_length",
        "source_line_count",
        "source_metadata",
        "selected_context",
        "scope",
        "assessment_only",
        "effective_resolved",
        "absolute_resolved",
        "execution_admitted",
        "inventory",
        "components",
        "resources",
        "issues",
        "blocked",
        "blocked_features",
        "source_coverage_complete",
        "questions",
        "requirements",
    ];
    expected.sort_unstable();
    assert_eq!(keys, expected); // Exact v2 root plus the three explicit v3 fields.
    assert_eq!(body["source_coverage_complete"], false);
    assert!(body["questions"].is_array());
    assert!(!body["requirements"].as_array().unwrap().is_empty());
    assert_eq!(body["source_sha256"], input["source_sha256"]);
    assert_eq!(body["source_byte_length"], SOURCE.len());
    assert_eq!(body["selected_context"], input["selected_context"]);
    assert_eq!(body["scope"], input["scope"]);
    let components = body["components"].as_array().unwrap();
    assert_eq!(
        components
            .iter()
            .map(|v| v["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        COMPONENTS
    );
    for name in ["ipv4_addresses", "nat", "identity", "inspection"] {
        assert!(
            body["resources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["component"] == name),
            "{name}"
        );
    }
    assert_read_only(&body);
    assert_eq!(
        serde_json::to_vec(&body).unwrap().as_slice(),
        bytes.as_slice()
    );
    let source_binding = analysis_body::SourceBinding::from_source(SOURCE).unwrap();
    let input_bytes = f.read("inputs");
    let input_ref = analysis_protocol::ArtifactRef {
        artifact_id: "inputs".into(),
        sha256: hex::encode(Sha256::digest(&input_bytes)),
        byte_length: input_bytes.len() as u64,
    };
    let binding =
        analysis_body::AssessmentBinding::from_inputs(&input_bytes, &input_ref, &source_binding)
            .unwrap();
    assert_eq!(
        analysis_body::gate_output(
            &bytes,
            analysis_protocol::OutputFormat::SourceAssessment,
            &source_binding,
            Some(&binding)
        )
        .unwrap(),
        bytes.as_slice()
    );
    assert_eq!(f.read("source").as_slice(), SOURCE);
    assert_eq!(input_bytes.as_slice(), serde_json::to_vec(&input).unwrap());
    let c = rusqlite::Connection::open(f.root.path().join("metadata.sqlite")).unwrap();
    c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    let reopened = bootstrap::Store::new(Arc::new(Mutex::new(c))).unwrap();
    assert_eq!(reopened.get("p", &a.job_id).unwrap(), *a);
    assert_eq!(
        reopened
            .cleanup_observation("p", &a.job_id, a.attempt)
            .unwrap(),
        Some(result.cleanup)
    );
    assert!(result.cleanup.leader_reaped);
    assert_eq!(result.cleanup.warning(), "FW_BOOTSTRAP_CLEANUP_UNCONFIRMED");
    f.assert_private_ciphertext(3);
    println!("FLOW_V3_PROOF installed_worker=true semantic=3 container=1 components=9 protected_blobs=3 observed_finish=true cleanup=unconfirmed body_bytes={} body_sha256={}", bytes.len(), result.artifact.sha256);
}
#[test]
fn incorrect_input_reference_hash_is_rejected_before_any_attempt() {
    let f = Fixture::new(&inputs());
    let bytes = f.read("inputs");
    let source = analysis_body::SourceBinding::from_source(SOURCE).unwrap();
    let reference = analysis_protocol::ArtifactRef {
        artifact_id: "inputs".into(),
        sha256: "0".repeat(64),
        byte_length: bytes.len() as u64,
    };
    assert!(analysis_body::AssessmentBinding::from_inputs(&bytes, &reference, &source).is_err());
    // This is a direct binding rejection, not a claimed worker/flow execution.
    assert!(f.boot.incomplete("p", None).unwrap().is_empty());
    assert_eq!(
        f.db.lock()
            .query_row(
                "SELECT count(*) FROM fw_migration_bootstrap_attempts",
                [],
                |r| r.get::<_, u32>(0)
            )
            .unwrap(),
        0
    );
    f.assert_private_ciphertext(2);
}
#[test]
fn malformed_v3_protected_bindings_do_not_finish_or_retry() {
    for mode in [
        "claimed_v2",
        "missing_component",
        "extra_component",
        "source_hash",
    ] {
        let mut input = inputs();
        match mode {
            "claimed_v2" => input["version"] = json!(2),
            "missing_component" => {
                input["component_decisions"]
                    .as_object_mut()
                    .unwrap()
                    .remove("nat");
            }
            "extra_component" => input["component_decisions"]["extra"] = Value::Null,
            "source_hash" => input["source_sha256"] = json!("0".repeat(64)),
            _ => (),
        }
        let f = Fixture::new(&input);
        let flow = f.flow();
        let ticket = flow.start_owned(&start()).unwrap();
        let owned = ticket.attempt().clone();
        let error = flow
            .run_started(ticket, limits(), Arc::new(AtomicBool::new(false)))
            .unwrap_err();
        assert_eq!(error.code, bootstrap_flow::Code::Body, "{mode}");
        assert_eq!(error.stop, bootstrap_flow::StopOutcome::Recorded, "{mode}");
        let stopped = error.attempt.unwrap();
        assert_eq!(stopped.state, State::Failed, "{mode}");
        assert_eq!(stopped.job_id, owned.job_id);
        assert_eq!(stopped.attempt, owned.attempt);
        assert_eq!(stopped.generation, owned.generation);
        assert_eq!(stopped.output_artifact_id, owned.output_artifact_id);
        assert!(stopped.result_artifact_id.is_none());
        assert_eq!(f.boot.get("p", &owned.job_id).unwrap(), *stopped);
        assert!(f.meta.artifact("p", &owned.output_artifact_id).is_err());
        assert!(f
            .boot
            .cleanup_observation("p", &owned.job_id, owned.attempt)
            .unwrap()
            .is_none());
        assert_eq!(
            f.db.lock()
                .query_row(
                    "SELECT count(*) FROM fw_migration_bootstrap_attempts",
                    [],
                    |r| r.get::<_, u32>(0)
                )
                .unwrap(),
            1
        );
        f.assert_private_ciphertext(2);
    }
}
